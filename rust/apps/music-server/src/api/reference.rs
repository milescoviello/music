use serde_json::{Map, Value, json};

use super::{ENDPOINTS, Endpoint, Kind, Needs, Parameter};

const ABOUT: &str = "The music server: the library, the devices, the history, and sonic's analysis. Every /v2 call \
                     takes a key: `Authorization: Bearer smk_...`.";

pub const PAGE: &str = r##"<!DOCTYPE html>
<html>
<head>
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<link type="text/css" rel="stylesheet" href="https://cdn.jsdelivr.net/npm/swagger-ui-dist@5/swagger-ui.css">
<title>Music - Swagger UI</title>
</head>
<body>
<div id="swagger-ui"></div>
<script src="https://cdn.jsdelivr.net/npm/swagger-ui-dist@5/swagger-ui-bundle.js"></script>
<script>
SwaggerUIBundle({
  url: "/openapi.json",
  dom_id: "#swagger-ui",
  layout: "BaseLayout",
  deepLinking: true,
  presets: [SwaggerUIBundle.presets.apis, SwaggerUIBundle.SwaggerUIStandalonePreset],
})
</script>
</body>
</html>
"##;

impl Kind {
    fn schema(self) -> Value {
        let kind = match self {
            Kind::Text => "string",
            Kind::Integer => "integer",
            Kind::Number => "number",
            Kind::Flag => "boolean",
        };
        json!({"type": kind})
    }

    fn value(self, text: &str) -> Value {
        match self {
            Kind::Text => json!(text),
            _ => serde_json::from_str(text).unwrap_or(Value::Null),
        }
    }
}

fn in_query(parameter: &Parameter) -> Value {
    let mut schema = parameter.kind.schema();
    if !parameter.default.is_empty() {
        schema["default"] = parameter.kind.value(parameter.default);
    }
    json!({"name": parameter.name, "in": "query", "required": parameter.is_required, "schema": schema})
}

fn in_path(path: &str) -> impl Iterator<Item = Value> {
    path.split('/').filter_map(|part| {
        let name = part.strip_prefix('{')?.strip_suffix('}')?;
        Some(json!({"name": name, "in": "path", "required": true, "schema": {"type": "string"}}))
    })
}

fn described(endpoint: &Endpoint, path: &str) -> Value {
    let mut parameters: Vec<Value> = in_path(path).collect();
    parameters.extend(endpoint.query.iter().map(in_query));
    let mut described = json!({
        "tags": [endpoint.tag], "summary": endpoint.summary, "parameters": parameters,
        "responses": {"200": {"description": "Done", "content": {"application/json": {"schema": {}}}}},
    });
    if !endpoint.note.is_empty() {
        described["description"] = json!(endpoint.note);
    }
    if endpoint.needs != Needs::Nothing {
        described["security"] = json!([{"key": []}]);
    }
    if endpoint.takes_a_body {
        let schema = json!({"type": if endpoint.path == "/link/frames" { "array" } else { "object" }});
        described["requestBody"] = json!({"required": true, "content": {"application/json": {"schema": schema}}});
    }
    described
}

pub fn document() -> Value {
    let mut paths: Map<String, Value> = Map::new();
    for endpoint in ENDPOINTS.iter().filter(|endpoint| endpoint.is_listed) {
        let path = format!("/v2{}", endpoint.path.replace("{*", "{"));
        let described = described(endpoint, &path);
        let of_path = paths.entry(path).or_insert_with(|| json!({}));
        for method in &endpoint.methods {
            of_path[method.as_str().to_lowercase()] = described.clone();
        }
    }
    json!({
        "openapi": "3.1.0", "info": {"title": "Music", "description": ABOUT, "version": "2"}, "paths": paths,
        "components": {"securitySchemes": {"key": {"type": "http", "scheme": "bearer"}}},
    })
}
