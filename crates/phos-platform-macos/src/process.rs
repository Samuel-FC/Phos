//! Ending the process (FB-65).

unsafe extern "C" {
    fn _exit(code: i32) -> !;
}

/// Ends the process now, without the C and C++ exit handlers of the
/// libraries loaded. Those take their state apart while their own threads
/// still run: a DeckLink driver calling back at that moment crashes, which
/// macOS reports as a crash of Phos. Everything Phos has to save or stop
/// must be done before; macOS frees the rest (devices, memory, ports).
pub fn end(code: u8) -> ! {
    // SAFETY: takes no pointers, has no preconditions and never returns.
    unsafe { _exit(i32::from(code)) }
}
