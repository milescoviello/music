use axum::body::Body;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde_json::json;

#[derive(Debug, Clone, PartialEq)]
pub struct Refused {
    pub status: u16,
    pub message: String,
}

impl Refused {
    pub fn new(status: u16, message: impl Into<String>) -> Refused {
        Refused {
            status,
            message: message.into(),
        }
    }
}

impl From<String> for Refused {
    fn from(message: String) -> Refused {
        Refused::new(500, message)
    }
}

impl From<rusqlite::Error> for Refused {
    fn from(error: rusqlite::Error) -> Refused {
        Refused::new(500, error.to_string())
    }
}

#[derive(Debug, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub kind: &'static str,
    pub cache: Option<&'static str>,
    pub body: Vec<u8>,
}

pub type Answer = Result<Reply, Refused>;

impl Reply {
    pub fn json(status: u16, body: &impl Serialize) -> Reply {
        match serde_json::to_vec(body) {
            Ok(body) => Reply {
                status,
                kind: "application/json",
                cache: None,
                body,
            },
            Err(error) => Reply::from(Refused::new(500, error.to_string())),
        }
    }
}

/// Unknown or not yet analysed is a 404, which the apps read as "fall back".
pub fn found(body: Option<impl Serialize>) -> Answer {
    body.map(|body| Reply::json(200, &body))
        .ok_or_else(|| Refused::new(404, "not analysed"))
}

pub fn ok(body: impl Serialize) -> Answer {
    Ok(Reply::json(200, &body))
}

impl From<Refused> for Reply {
    fn from(refused: Refused) -> Reply {
        Reply {
            status: refused.status,
            kind: "application/json",
            cache: None,
            body: json!({"error": refused.message}).to_string().into_bytes(),
        }
    }
}

impl IntoResponse for Reply {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let mut response = (status, [(header::CONTENT_TYPE, self.kind)], Body::from(self.body)).into_response();
        if let Some(cache) = self.cache {
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, header::HeaderValue::from_static(cache));
        }
        response
    }
}
