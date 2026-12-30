//! What is in an open vault, for the page of the window: pictures, films, sounds and PDF files. It comes from the service piece by
//! piece and is only ever in memory. The page itself reads texts.

use crate::Link;
use serde_json::json;
use std::sync::Arc;
use tauri::http::{Request, Response, StatusCode, header};
use tauri::{Manager, UriSchemeContext, UriSchemeResponder, Wry};

pub const SCHEME: &str = "vault";
/// So much goes in one answer when a film is played.
const PIECE: u64 = 4 << 20;
/// More than this is not shown in one piece.
const MOST: u64 = 600 << 20;

/// Only what the page shows. Nothing that could be a page of its own is ever given as one.
fn kind(path: &str) -> Option<&'static str> {
    let end = path.rsplit_once('.')?.1.to_lowercase();
    Some(match end.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        "mp4" | "m4v" | "mov" => "video/mp4",
        "webm" | "mkv" => "video/webm",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "pdf" => "application/pdf",
        _ => return None,
    })
}

/// `%C3%A4` is an ä.
fn plain(text: &str) -> Option<String> {
    let (mut out, mut rest) = (Vec::new(), text.as_bytes());
    while let [first, more @ ..] = rest {
        rest = if *first == b'%' {
            out.push(u8::from_str_radix(std::str::from_utf8(more.get(..2)?).ok()?, 16).ok()?);
            &more[2..]
        } else {
            out.push(*first);
            more
        };
    }
    String::from_utf8(out).ok()
}

/// From where to where. The end is not in it any more, and None says that it goes to the end of the file.
fn range(text: &str) -> Option<(u64, Option<u64>)> {
    let (from, to) = text.strip_prefix("bytes=")?.split_once('-')?;
    let to = if to.is_empty() { None } else { Some(to.parse::<u64>().ok()?.checked_add(1)?) };
    Some((from.parse().ok()?, to))
}

fn no(code: StatusCode) -> Response<Vec<u8>> {
    let mut answer = Response::new(Vec::new());
    *answer.status_mut() = code;
    answer
}

async fn find(link: &Link, request: &Request<Vec<u8>>) -> Result<Response<Vec<u8>>, StatusCode> {
    let path = request.uri().path().strip_prefix('/').ok_or(StatusCode::NOT_FOUND)?;
    let (id, path) = path.split_once('/').ok_or(StatusCode::NOT_FOUND)?;
    let path = plain(path).ok_or(StatusCode::BAD_REQUEST)?;
    let kind = kind(&path).ok_or(StatusCode::UNSUPPORTED_MEDIA_TYPE)?;
    let client = link.client().await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let read = async |at: u64, size: u64| {
        let part = client.call("vault_read", json!({ "id": id, "path": path, "at": at, "size": size })).await;
        let part = part.map_err(|_| StatusCode::NOT_FOUND)?;
        let data = part["data"].as_str().and_then(|d| data_encoding::BASE64.decode(d.as_bytes()).ok());
        data.map(|data| (data, part["size"].as_u64().unwrap_or(0))).ok_or(StatusCode::BAD_GATEWAY)
    };
    let answer = Response::builder()
        .header(header::CONTENT_TYPE, kind)
        .header(header::ACCEPT_RANGES, "bytes")
        // Nothing of it may be kept on the disk.
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    // A picture that is made of text can do nothing but be drawn.
    let answer = if kind == "image/svg+xml" {
        answer.header(header::CONTENT_SECURITY_POLICY, "sandbox; default-src 'none'; style-src 'unsafe-inline'")
    } else {
        answer
    };
    let wanted = request.headers().get(header::RANGE).and_then(|r| range(r.to_str().ok()?));
    let (answer, body) = if let Some((from, to)) = wanted {
        let most = to.map_or(PIECE, |to| to.saturating_sub(from)).min(PIECE);
        let (data, size) = read(from, most).await?;
        if data.is_empty() {
            let answer = answer.status(StatusCode::RANGE_NOT_SATISFIABLE);
            (answer.header(header::CONTENT_RANGE, format!("bytes */{size}")), data)
        } else {
            let says = format!("bytes {from}-{}/{size}", from + data.len() as u64 - 1);
            (answer.status(StatusCode::PARTIAL_CONTENT).header(header::CONTENT_RANGE, says), data)
        }
    } else {
        let (mut all, size) = read(0, PIECE).await?;
        if size > MOST {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        while (all.len() as u64) < size {
            let (more, _) = read(all.len() as u64, PIECE).await?;
            if more.is_empty() {
                return Err(StatusCode::BAD_GATEWAY);
            }
            all.extend_from_slice(&more);
        }
        (answer, all)
    };
    answer.body(body).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

pub fn answer(context: UriSchemeContext<'_, Wry>, request: Request<Vec<u8>>, responder: UriSchemeResponder) {
    let link = context.app_handle().state::<Arc<Link>>().inner().clone();
    let main = context.webview_label() == "main";
    tauri::async_runtime::spawn(async move {
        let answer = if main { find(&link, &request).await } else { Err(StatusCode::FORBIDDEN) };
        responder.respond(answer.unwrap_or_else(no));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_page_asks_for() {
        assert_eq!(plain("a%20b/%F0%9F%90%B8.png").as_deref(), Some("a b/🐸.png"));
        assert_eq!((plain("%"), plain("%4"), plain("%zz"), plain("%ff")), (None, None, None, None));
        assert_eq!((range("bytes=0-"), range("bytes=5-9")), (Some((0, None)), Some((5, Some(10)))));
        assert_eq!((range("bytes=-5"), range("lines=1-2"), range("bytes=a-b")), (None, None, None));
        assert_eq!((kind("x/a.JPG"), kind("a.html"), kind("a")), (Some("image/jpeg"), None, None));
    }
}
