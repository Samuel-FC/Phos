//! The connectors, kept open for as long as Phos runs (FB-65).
//!
//! The driver reports each connector when it arrives and when it leaves
//! (`IDeckLinkDiscovery`), and Phos holds on to every one. Listing them with
//! the driver's iterator instead opens and closes each connector every time;
//! closing one now and then pulled a system port away while macOS was still
//! watching it, which ended the app in the middle of a service. So nothing
//! here is ever given back to the driver: a connector that left is forgotten,
//! not released.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::raw::{
    self, Callback, Com, DeckLinkVtbl, DeviceCallbackVtbl, DiscoveryVtbl, InputVtbl, OutputVtbl,
    This,
};
use crate::{Device, LoadError};

/// How long to wait for the first connector when the driver is loaded (it
/// reports them from a thread of its own)…
const FIRST_WITHIN: Duration = Duration::from_secs(1);
/// …and, after each one, for the next.
const NEXT_WITHIN: Duration = Duration::from_millis(100);

/// What a connector is, with the interfaces it is used through.
pub(crate) struct Described {
    pub(crate) device: Device,
    pub(crate) output: Option<Com<OutputVtbl>>,
    pub(crate) input: Option<Com<InputVtbl>>,
}

struct Connector {
    link: Com<DeckLinkVtbl>,
    /// Read once: the interfaces must stay open too.
    described: Mutex<Option<Arc<Described>>>,
}

impl Connector {
    fn described(&self) -> Option<Arc<Described>> {
        let mut described = self
            .described
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if described.is_none() {
            *described = crate::describe(&self.link).map(Arc::new);
        }
        described.clone()
    }
}

#[derive(Default)]
struct Shared {
    present: Mutex<Vec<Arc<Connector>>>,
    arrived: Condvar,
}

impl Shared {
    fn present(&self) -> MutexGuard<'_, Vec<Arc<Connector>>> {
        self.present.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

type Me = Callback<DeviceCallbackVtbl, Arc<Shared>>;

static CALLBACK: DeviceCallbackVtbl = DeviceCallbackVtbl {
    base: raw::Unknown {
        query_interface: Me::query_interface,
        add_ref: Me::add_ref,
        release: Me::release,
    },
    device_arrived,
    device_removed,
    destructors: [raw::no_destructor; 2],
};

unsafe extern "C" fn device_arrived(this: This, device: This) -> raw::HResult {
    raw::guarded(|| {
        // SAFETY: the driver calls back with the object it was given.
        let shared = unsafe { Me::state(this) };
        // SAFETY: an `IDeckLink` lent for this call; we add our reference.
        let Some(link) = (unsafe { Com::<DeckLinkVtbl>::borrowed(device) }) else {
            return raw::S_OK;
        };
        // Only noted here: it is asked about itself on the caller's thread.
        shared.present().push(Arc::new(Connector {
            link,
            described: Mutex::default(),
        }));
        shared.arrived.notify_all();
        raw::S_OK
    })
}

unsafe extern "C" fn device_removed(this: This, device: This) -> raw::HResult {
    raw::guarded(|| {
        // SAFETY: the driver calls back with the object it was given.
        let shared = unsafe { Me::state(this) };
        let mut present = shared.present();
        if let Some(at) = present.iter().position(|c| c.link.raw() == device) {
            // Never released (see the module's notes).
            std::mem::forget(present.remove(at));
        }
        raw::S_OK
    })
}

/// The connectors there now, as the driver reports them.
pub(crate) struct Connectors {
    shared: Arc<Shared>,
    /// Both stay for good, like the API itself.
    _discovery: Com<DiscoveryVtbl>,
    _callback: crate::SendPtr,
}

impl Connectors {
    /// Asks the driver to report its connectors, and waits a moment for the
    /// ones there now.
    pub(crate) fn watch(discovery: Com<DiscoveryVtbl>) -> Result<Self, LoadError> {
        let shared: Arc<Shared> = Arc::default();
        let callback = Me::create(&CALLBACK, raw::IID_DEVICE_CALLBACK, Arc::clone(&shared));
        // SAFETY: a live discovery object and our callback object, whose
        // reference is never given back.
        let hr =
            unsafe { (discovery.vtbl().install_device_notifications)(discovery.raw(), callback) };
        if hr != raw::S_OK {
            return Err(LoadError::Unusable(format!(
                "InstallDeviceNotifications failed (0x{:08X})",
                hr as u32
            )));
        }
        let mut present = shared.present();
        let mut wait = FIRST_WITHIN;
        loop {
            let known = present.len();
            let (now, _) = shared
                .arrived
                .wait_timeout_while(present, wait, |p| p.len() == known)
                .unwrap_or_else(PoisonError::into_inner);
            present = now;
            if present.len() == known {
                break;
            }
            wait = NEXT_WITHIN;
        }
        drop(present);
        Ok(Self {
            shared,
            _discovery: discovery,
            _callback: crate::SendPtr(callback),
        })
    }

    /// Every connector with its id, sorted by name. Two connectors never
    /// share an id: the later one gets its place in the list added.
    pub(crate) fn list(&self) -> Vec<(String, Arc<Described>)> {
        // Asked outside the lock: the driver may be reporting one meanwhile.
        let present = self.shared.present().clone();
        let mut found: Vec<Arc<Described>> = present.iter().filter_map(|c| c.described()).collect();
        found.sort_by(|a, b| a.device.name.cmp(&b.device.name));
        let mut list: Vec<(String, Arc<Described>)> = Vec::with_capacity(found.len());
        for (i, described) in found.into_iter().enumerate() {
            let mut id = described.device.id.clone();
            if list.iter().any(|(known, _)| *known == id) {
                id = format!("{id}#{i}");
            }
            list.push((id, described));
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::raw::{AttributesVtbl, HResult, Iid};

    /// A connector that counts how often it is asked about itself; its
    /// `Arc` tells whether the driver's object still lives.
    type Asked = Arc<AtomicUsize>;
    type Link = Callback<DeckLinkVtbl, Asked>;
    type Attributes = Callback<AttributesVtbl, ()>;

    static LINK: DeckLinkVtbl = DeckLinkVtbl {
        base: raw::Unknown {
            query_interface: ask,
            add_ref: Link::add_ref,
            release: Link::release,
        },
        get_model_name: no_text,
        get_display_name: no_text,
    };

    static ATTRIBUTES: AttributesVtbl = AttributesVtbl {
        base: raw::Unknown {
            query_interface: Attributes::query_interface,
            add_ref: Attributes::add_ref,
            release: Attributes::release,
        },
        get_flag: no_flag,
        get_int: seven,
        get_float: 0,
        get_string: no_attribute_text,
    };

    unsafe extern "C" fn ask(this: This, iid: Iid, out: *mut This) -> HResult {
        // SAFETY: called with a `Link`, and a place for the interface.
        unsafe {
            *out = std::ptr::null_mut();
            if iid != raw::IID_PROFILE_ATTRIBUTES_V15_3_1 {
                return raw::E_NOINTERFACE;
            }
            Link::state(this).fetch_add(1, Ordering::Relaxed);
            *out = Attributes::create(&ATTRIBUTES, iid, ());
        }
        raw::S_OK
    }

    unsafe extern "C" fn no_text(_: This, _: *mut raw::CfString) -> HResult {
        raw::E_NOINTERFACE
    }

    unsafe extern "C" fn no_attribute_text(_: This, _: u32, _: *mut raw::CfString) -> HResult {
        raw::E_NOINTERFACE
    }

    unsafe extern "C" fn no_flag(_: This, _: u32, _: *mut bool) -> HResult {
        raw::E_NOINTERFACE
    }

    /// Every number is 7, so both connectors want the same id.
    unsafe extern "C" fn seven(_: This, _: u32, value: *mut i64) -> HResult {
        // SAFETY: the caller's place for the number.
        unsafe { *value = 7 };
        raw::S_OK
    }

    type Discovery = Callback<DiscoveryVtbl, Mutex<Vec<Asked>>>;

    /// Reports two connectors as the driver does: lent for the call, then
    /// given back.
    unsafe extern "C" fn install(this: This, callback: This) -> HResult {
        // SAFETY: called with a `Discovery` and Phos's callback object.
        unsafe {
            let asked = Discovery::state(this).lock().expect("lock").clone();
            let links: Vec<This> = asked
                .into_iter()
                .map(|a| Link::create(&LINK, raw::IID_UNKNOWN, a))
                .collect();
            for link in &links {
                (CALLBACK.device_arrived)(callback, *link);
                raw::release::<DeckLinkVtbl, Asked>(*link);
            }
        }
        raw::S_OK
    }

    #[test]
    fn connectors_are_read_once_and_never_released() {
        let asked: Vec<Asked> = vec![Arc::default(), Arc::default()];
        let discovery = Discovery::create(
            Box::leak(Box::new(DiscoveryVtbl::for_test(
                raw::Unknown {
                    query_interface: Discovery::query_interface,
                    add_ref: Discovery::add_ref,
                    release: Discovery::release,
                },
                install,
            ))),
            raw::IID_UNKNOWN,
            Mutex::new(asked.clone()),
        );
        // SAFETY: a new object with one reference, implementing the vtable.
        let discovery = unsafe { Com::from_raw(discovery) }.expect("made");
        let connectors = Connectors::watch(discovery).expect("watching");
        for _ in 0..100 {
            let ids: Vec<String> = connectors.list().into_iter().map(|(id, _)| id).collect();
            assert_eq!(ids, ["00000007-7", "00000007-7#1"]);
        }
        let reads = |a: &Asked| a.load(Ordering::Relaxed);
        assert_eq!(asked.iter().map(reads).collect::<Vec<_>>(), [1, 1]);

        // One is unplugged: it leaves the list, still not released.
        let gone = connectors.shared.present()[0].link.raw();
        // SAFETY: our callback object, and a connector it was given.
        unsafe { (CALLBACK.device_removed)(connectors._callback.0, gone) };
        assert_eq!(connectors.list().len(), 1);
        for a in &asked {
            // This test's, the discovery's list, and the connector's own.
            assert_eq!(Arc::strong_count(a), 3, "a connector was released");
        }
    }
}
