//! The MCP server (L-01): Model Context Protocol over Streamable HTTP at
//! `/mcp` on the API's port, behind the same optional bearer token.
//!
//! Every [`Command`] variant is a tool, generated from the Command JSON
//! Schema: `scene.take` becomes the tool `scene_take`, its doc comment the
//! description and its fields the input (with only the `$defs` it uses).
//! A call runs the command on the engine like `POST /api/v1/command`. The
//! state is two resources, `probs://status` (what the remotes show) and
//! `probs://state` (the whole snapshot), and the tool `get_status` returns
//! the status for clients that do not read resources.
//!
//! Stateless (no sessions), JSON responses: every request stands alone.

use std::collections::HashMap;
use std::sync::Arc;

use probs_core::command::{Command, Origin};
use probs_core::{EngineHandle, clock, status};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    JsonObject, ListResourcesResult, ListToolsResult, PaginatedRequestParams,
    ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult, Resource,
    ResourceContents, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData as McpError, RoleServer, ServerHandler};
use serde_json::{Map, Value, json};

/// The tool that returns the status.
const STATUS_TOOL: &str = "get_status";
const STATUS_URI: &str = "probs://status";
const STATE_URI: &str = "probs://state";

/// The MCP endpoint, to mount at `/mcp`.
pub(crate) fn service(engine: EngineHandle) -> StreamableHttpService<Probs, NeverSessionManager> {
    let tools = Arc::new(Tools::from_schema());
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        // Phones and other Macs reach the API by its LAN address; the
        // bearer token guards it, as it does the rest of the API.
        .disable_allowed_hosts();
    StreamableHttpService::new(
        move || {
            Ok(Probs {
                engine: engine.clone(),
                tools: Arc::clone(&tools),
            })
        },
        Arc::new(NeverSessionManager::default()),
        config,
    )
}

/// The tools made from the Command schema, and the command each runs.
pub(crate) struct Tools {
    list: Vec<Tool>,
    /// Tool name → the command's `type`.
    commands: HashMap<String, String>,
}

impl Tools {
    pub(crate) fn from_schema() -> Self {
        let schema = serde_json::to_value(schemars::schema_for!(Command)).unwrap_or_default();
        let defs = schema
            .get("$defs")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut list = vec![Tool::new(
            STATUS_TOOL,
            "What ProBS shows now: each screen's scene on air and cued, the \
             lyrics, Bible passage, slideshows, timers, messages, outputs and \
             livestreams. Read it before changing anything.",
            object(json!({"type": "object", "properties": {}})),
        )];
        let mut commands = HashMap::new();
        for variant in schema
            .get("oneOf")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(kind) = variant
                .pointer("/properties/type/const")
                .and_then(Value::as_str)
            else {
                continue;
            };
            let name = kind.replace('.', "_");
            let mut input = variant.clone();
            let description = input
                .as_object_mut()
                .and_then(|o| o.remove("description"))
                .and_then(|d| d.as_str().map(str::to_owned))
                .unwrap_or_else(|| format!("Runs the ProBS command `{kind}`."));
            if let Some(properties) = input.get_mut("properties").and_then(Value::as_object_mut) {
                properties.remove("type");
            }
            if let Some(required) = input.get_mut("required").and_then(Value::as_array_mut) {
                required.retain(|r| r != "type");
            }
            let used = used_defs(&input, &defs);
            if !used.is_empty() {
                input["$defs"] = Value::Object(used);
            }
            list.push(Tool::new(name.clone(), description, object(input)));
            commands.insert(name, kind.to_owned());
        }
        Self { list, commands }
    }

    /// The command a tool call runs: its arguments with the command's type.
    pub(crate) fn command(
        &self,
        name: &str,
        arguments: Option<JsonObject>,
    ) -> Result<Command, String> {
        let kind = self
            .commands
            .get(name)
            .ok_or_else(|| format!("no tool called {name}"))?;
        let mut body = arguments.unwrap_or_default();
        body.insert("type".into(), Value::String(kind.clone()));
        serde_json::from_value(Value::Object(body)).map_err(|e| e.to_string())
    }

    #[cfg(test)]
    pub(crate) fn list(&self) -> &[Tool] {
        &self.list
    }
}

fn object(value: Value) -> JsonObject {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

/// The `$defs` a schema refers to, followed through the defs themselves.
fn used_defs(schema: &Value, defs: &Map<String, Value>) -> Map<String, Value> {
    let mut used = Map::new();
    let mut pending = Vec::new();
    refs(schema, &mut pending);
    while let Some(name) = pending.pop() {
        if used.contains_key(&name) {
            continue;
        }
        if let Some(def) = defs.get(&name) {
            refs(def, &mut pending);
            used.insert(name, def.clone());
        }
    }
    used
}

fn refs(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            if let Some(name) = map
                .get("$ref")
                .and_then(Value::as_str)
                .and_then(|r| r.strip_prefix("#/$defs/"))
            {
                out.push(name.to_owned());
            }
            map.values().for_each(|v| refs(v, out));
        }
        Value::Array(items) => items.iter().for_each(|v| refs(v, out)),
        _ => {}
    }
}

/// One MCP request's handler.
#[derive(Clone)]
pub(crate) struct Probs {
    engine: EngineHandle,
    tools: Arc<Tools>,
}

impl Probs {
    fn status(&self) -> String {
        let status = status::status(&self.engine.snapshot(), clock::now_ms(), clock::wall_ms());
        serde_json::to_string_pretty(&status).unwrap_or_default()
    }

    /// Runs a command off the async runtime; the reply or the error as JSON.
    async fn run(&self, command: Command) -> CallToolResult {
        let engine = self.engine.clone();
        match tokio::task::spawn_blocking(move || engine.execute(command, Origin::Api)).await {
            Ok(Ok(reply)) => {
                let mut body = json!({"ok": true});
                if let Some(created) = reply.created {
                    body["created"] = Value::String(created);
                }
                if let Some(changed) = reply.changed {
                    body["changed"] = json!(changed);
                }
                CallToolResult::success(vec![ContentBlock::text(body.to_string())])
            }
            Ok(Err(error)) => CallToolResult::error(vec![ContentBlock::text(error.to_string())]),
            Err(_) => CallToolResult::error(vec![ContentBlock::text("the engine stopped")]),
        }
    }
}

impl ServerHandler for Probs {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
        )
        .with_server_info(Implementation::new("ProBS", probs_core::VERSION))
        .with_instructions(
            "ProBS runs a church's screens: each screen shows scenes (layers of \
             elements) on air, with a cued scene in studio mode. Call get_status \
             first to see the screens, scenes, lyrics, Bible, slideshows and \
             timers by name. Every other tool is one ProBS command; screens, \
             scenes and elements are referred to by name or id. Changes are \
             live in the room: take scenes only when asked.",
        )
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        Ok(ListToolsResult::with_all_items(self.tools.list.clone()))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.tools.list.iter().find(|t| t.name == name).cloned()
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        if request.name == STATUS_TOOL {
            let text = self.status();
            return Ok(CallToolResult::success(vec![ContentBlock::text(text)]).into());
        }
        match self.tools.command(&request.name, request.arguments) {
            Ok(command) => Ok(self.run(command).await.into()),
            Err(why) => Err(McpError::invalid_params(why, None)),
        }
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        let mut status = Resource::new(STATUS_URI, "status");
        status.description = Some("What the screens show now, as the remotes see it.".into());
        status.mime_type = Some("application/json".into());
        let mut state = Resource::new(STATE_URI, "state");
        state.description = Some("The whole project and live state.".into());
        state.mime_type = Some("application/json".into());
        Ok(ListResourcesResult::with_all_items(vec![status, state]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, McpError> {
        let text = match request.uri.as_str() {
            STATUS_URI => self.status(),
            STATE_URI => serde_json::to_string(&*self.engine.snapshot()).unwrap_or_default(),
            other => {
                return Err(McpError::resource_not_found(
                    format!("no resource {other}"),
                    None,
                ));
            }
        };
        Ok(ReadResourceResult::new(vec![ResourceContents::text(text, request.uri)]).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_is_a_tool_with_its_own_schema() {
        let tools = Tools::from_schema();
        let schema = serde_json::to_value(schemars::schema_for!(Command)).unwrap();
        let variants = schema["oneOf"].as_array().unwrap().len();
        assert_eq!(
            tools.list().len(),
            variants + 1,
            "a tool per command and get_status"
        );
        let take = tools
            .list()
            .iter()
            .find(|t| t.name == "scene_take")
            .expect("scene.take is a tool");
        assert!(take.description.as_deref().is_some_and(|d| !d.is_empty()));
        let input = Value::Object((*take.input_schema).clone());
        assert!(
            input.pointer("/properties/type").is_none(),
            "the type is implied"
        );
        assert!(
            !input["required"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r == "type"),
            "{input}"
        );
        // Only the definitions a tool uses travel with it.
        for tool in tools.list() {
            let input = Value::Object((*tool.input_schema).clone());
            let mut wanted = Vec::new();
            refs(&input, &mut wanted);
            let defs = input.get("$defs").and_then(Value::as_object);
            for name in wanted {
                assert!(
                    defs.is_some_and(|d| d.contains_key(&name)),
                    "{} misses {name}",
                    tool.name
                );
            }
            assert!(
                tool.name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_'),
                "{}",
                tool.name
            );
        }
    }

    #[test]
    fn a_tool_call_becomes_its_command() {
        let tools = Tools::from_schema();
        let args = object(json!({"screen": "Main", "scene": "Welcome"}));
        let command = tools.command("scene_take", Some(args)).unwrap();
        let back = serde_json::to_value(&command).unwrap();
        assert_eq!(back["type"], "scene.take");
        assert_eq!(back["scene"], "Welcome");
        assert!(tools.command("no_such_tool", None).is_err());
        assert!(
            tools.command("project_replace_paths", None).is_err(),
            "missing fields"
        );
    }
}
