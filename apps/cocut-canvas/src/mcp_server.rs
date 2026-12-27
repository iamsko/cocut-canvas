//! Dependency-free JSON-RPC 2.0 over stdio MCP server for CoCut Canvas.
//!
//! Exposes:
//! - `canvas_status`
//! - `photo_execute`, `photo_commands`
//! - `vector_execute`, `vector_commands`
//! - `light_execute`, `light_commands`
//! - `still_studio_run`

use std::io::{BufRead, Write};

use serde_json::{Value, json};

use crate::still_tools::{self, StillSessions};

const PROTOCOL_VERSION: &str = "2024-11-05";

#[derive(Default)]
struct McpState {
    photo: Option<photocraft_engine::Session>,
    vector: Option<vectorcraft_engine::Session>,
    light: Option<lightcraft_engine::Session>,
    still: StillSessions,
}

impl McpState {
    fn photo_mut(&mut self) -> &mut photocraft_engine::Session {
        self.photo.get_or_insert_with(photocraft_engine::Session::new)
    }

    fn vector_mut(&mut self) -> &mut vectorcraft_engine::Session {
        self.vector.get_or_insert_with(vectorcraft_engine::Session::new)
    }

    fn light_mut(&mut self) -> &mut lightcraft_engine::Session {
        self.light.get_or_insert_with(lightcraft_engine::Session::with_native_fs)
    }

    fn status(&self) -> Value {
        let photo_cmds = photocraft_engine::studio::list_engine_commands();
        let vector_cmds = vectorcraft_engine::studio::list_engine_commands();
        let light_count = self
            .light
            .as_ref()
            .map(|s| lightcraft_engine::list_engine_commands(s))
            .and_then(|v| v.as_array().map(Vec::len))
            .unwrap_or_else(|| lightcraft_engine::command_specs().len());

        json!({
            "app": "CoCut Canvas",
            "version": env!("CARGO_PKG_VERSION"),
            "studios": ["photo", "illustration", "develop_raw"],
            "still_tools": ["typeforge", "layoutdeck", "creatorpack", "assetvault", "whiteboard"],
            "initialized": {
                "photo": self.photo.is_some(),
                "vector": self.vector.is_some(),
                "light": self.light.is_some(),
            },
            "command_counts": {
                "photo": photo_cmds.as_array().map_or(0, Vec::len),
                "vector": vector_cmds.get("commands").and_then(Value::as_array).map_or(0, Vec::len),
                "light": light_count,
            }
        })
    }

    fn call_tool(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        match name {
            "canvas_status" => Ok(self.status()),
            "photo_commands" => Ok(photocraft_engine::studio::list_engine_commands()),
            "photo_execute" => {
                let id = required_str(args, "id")?;
                let params = args.get("params").cloned().unwrap_or_else(|| json!({}));
                self.photo_mut().execute(id, params).map_err(|e| e.to_string())
            }
            "vector_commands" => Ok(vectorcraft_engine::studio::list_engine_commands()),
            "vector_execute" => {
                let id = required_str(args, "id")?;
                let params = args.get("params").cloned().unwrap_or_else(|| json!({}));
                self.vector_mut().execute(id, &params).map_err(|e| e.to_string())
            }
            "light_commands" => {
                let session = self.light_mut();
                Ok(lightcraft_engine::list_engine_commands(session))
            }
            "light_execute" => {
                let id = required_str(args, "id")?;
                let params = args.get("params").cloned().unwrap_or_else(|| json!({}));
                self.light_mut().execute(id, &params).map_err(|e| e.to_string())
            }
            "still_studio_run" => {
                let studio = required_str(args, "studio")?;
                let command = required_str(args, "command")?;
                let params = args.get("params").cloned().unwrap_or_else(|| json!({}));
                still_tools::dispatch_headless_still(studio, command, params, &mut self.still)
            }
            other => Err(format!("unknown tool: `{other}`")),
        }
    }
}

pub fn run_stdio() -> Result<(), String> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    let mut state = McpState::default();
    let mut line = String::new();

    loop {
        line.clear();
        let read = reader.read_line(&mut line).map_err(|e| format!("stdin read failed: {e}"))?;
        if read == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let request: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                let resp = rpc_error(Value::Null, -32700, &format!("parse error: {err}"));
                write_json_line(&mut writer, &resp)?;
                continue;
            }
        };
        if let Some(response) = handle_request(&mut state, &request) {
            write_json_line(&mut writer, &response)?;
        }
    }
    Ok(())
}

fn handle_request(state: &mut McpState, request: &Value) -> Option<Value> {
    let id = request.get("id").cloned();
    let method = request.get("method").and_then(Value::as_str).unwrap_or("");
    let params = request.get("params").unwrap_or(&Value::Null);

    // Notifications carry no `id` and expect no response.
    if method == "notifications/initialized" || id.is_none() {
        return None;
    }
    let resp_id = id.unwrap_or(Value::Null);

    let response = match method {
        "initialize" => rpc_result(
            resp_id,
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "cocut-canvas",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }),
        ),
        "ping" => rpc_result(resp_id, json!({})),
        "tools/list" => rpc_result(resp_id, json!({ "tools": tool_definitions() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").unwrap_or(&Value::Null);
            match state.call_tool(name, args) {
                Ok(value) => {
                    let text = serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string());
                    rpc_result(
                        resp_id,
                        json!({
                            "content": [{ "type": "text", "text": text }],
                            "isError": false,
                        }),
                    )
                }
                Err(err) => rpc_result(
                    resp_id,
                    json!({
                        "content": [{ "type": "text", "text": err }],
                        "isError": true,
                    }),
                ),
            }
        }
        other => rpc_error(resp_id, -32601, &format!("method not found: {other}")),
    };
    Some(response)
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "canvas_status",
            "description": "Return CoCut Canvas version, active studios, and command counts.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "photo_commands",
            "description": "List all Photo engine commands.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "photo_execute",
            "description": "Execute a Photo engine command by id with JSON params.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "params": { "type": "object" }
                },
                "required": ["id"]
            }
        },
        {
            "name": "vector_commands",
            "description": "List all Illustration / Vector engine commands.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "vector_execute",
            "description": "Execute an Illustration / Vector engine command by id with JSON params.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "params": { "type": "object" }
                },
                "required": ["id"]
            }
        },
        {
            "name": "light_commands",
            "description": "List all Develop RAW engine commands.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "light_execute",
            "description": "Execute a Develop RAW engine command by id with JSON params.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "params": { "type": "object" }
                },
                "required": ["id"]
            }
        },
        {
            "name": "still_studio_run",
            "description": "Run a command on a built-in still studio (typeforge, layoutdeck, creatorpack, assetvault, whiteboard). Pass command=\"list\" to inspect commands.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "studio": {
                        "type": "string",
                        "enum": ["typeforge", "layoutdeck", "creatorpack", "assetvault", "whiteboard"]
                    },
                    "command": { "type": "string" },
                    "params": { "type": "object" }
                },
                "required": ["studio", "command"]
            }
        }
    ])
}

fn required_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("missing required string argument `{key}`"))
}

fn rpc_result(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message,
        }
    })
}

fn write_json_line(writer: &mut impl Write, value: &Value) -> Result<(), String> {
    let encoded = serde_json::to_string(value).map_err(|e| format!("JSON encode failed: {e}"))?;
    writer.write_all(encoded.as_bytes()).map_err(|e| format!("stdout write failed: {e}"))?;
    writer.write_all(b"\n").map_err(|e| format!("stdout write failed: {e}"))?;
    writer.flush().map_err(|e| format!("stdout flush failed: {e}"))
}
