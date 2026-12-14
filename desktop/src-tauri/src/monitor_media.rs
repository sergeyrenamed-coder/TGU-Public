//! Fixed public media only. Use the already connected diagnostic TLS stream.
//! Do not follow redirects, forward credentials, or store response content.
use crate::diagnostics::NetworkCheck;
use http_body_util::{BodyExt, Empty, Limited};
use hyper::{body::Bytes, client::conn::http1, Request};
use hyper_util::rt::TokioIo;
use tokio::io::{AsyncRead, AsyncWrite};

pub const HOSTS: [&str; 2] = ["i.ytimg.com", "cdn.discordapp.com"];
const LIMIT: usize = 128 * 1024;

fn valid_image(kind: &str, data: &[u8]) -> bool {
    data.len() > 32 && match kind {
        "image/jpeg" => data.starts_with(b"\xff\xd8\xff") && data.ends_with(b"\xff\xd9"),
        "image/png" => data.starts_with(b"\x89PNG\r\n\x1a\n")
            && data.ends_with(b"IEND\xaeB\x60\x82"),
        _ => false,
    }
}

pub async fn download<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S, check: &mut NetworkCheck,
) -> Result<(), &'static str> {
    let (path, kind) = match check.host.as_str() {
        "i.ytimg.com" => ("/vi/jNQXAC9IVRw/default.jpg", "image/jpeg"),
        "cdn.discordapp.com" => ("/embed/avatars/0.png", "image/png"),
        _ => return Err("unsupported_host"),
    };
    let request = Request::get(path)
        .header("Host", check.host.as_str()).header("Accept", kind)
        .header("User-Agent", "TGU-Desktop-Diagnostics/0.6")
        .header("Connection", "close").header("Accept-Encoding", "identity")
        .body(Empty::<Bytes>::new()).map_err(|_| "invalid_request")?;
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream)).await
        .map_err(|_| "http_setup_failed")?;
    let receive = async {
        let response = sender.send_request(request).await.map_err(|_| "headers_failed")?;
        check.http_status = Some(response.status().as_u16());
        check.tls_http = true;
        if response.status() != 200 { return Err("media_http_status"); }
        let mime = response.headers().get("content-type").and_then(|v| v.to_str().ok())
            .and_then(|s| s.split(';').next()).unwrap_or("").trim();
        if !mime.eq_ignore_ascii_case(kind) { return Err("media_content_type"); }
        if response.headers().get("content-length").and_then(|v| v.to_str().ok())
            .and_then(|n| n.parse::<u64>().ok()).is_some_and(|n| n > LIMIT as u64) {
            return Err("media_too_large");
        }
        let body = Limited::new(response.into_body(), LIMIT).collect().await
            .map_err(|_| "media_body_error")?.to_bytes();
        check.media_bytes = Some(body.len() as u64);
        if valid_image(kind, &body) { Ok(()) } else { Err("media_invalid_image") }
    };
    // Drive HTTP and the response together. Dropping this future cancels both.
    tokio::pin!(receive);
    tokio::select! {
        result = &mut receive => result,
        _ = connection => receive.await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn probe(headers: &str, data: &[u8]) -> (NetworkCheck, Result<(), &'static str>) {
        let (client, mut server) = tokio::io::duplex(8192);
        let mut check = NetworkCheck { host: HOSTS[0].into(), ..Default::default() };
        let peer = async {
            let mut request = vec![];
            while !request.ends_with(b"\r\n\r\n") { request.push(server.read_u8().await.unwrap()); }
            assert!(request.starts_with(b"GET /vi/"));
            server.write_all(headers.as_bytes()).await.unwrap();
            server.write_all(data).await.unwrap();
            server.shutdown().await.unwrap();
        };
        let (outcome, _) = tokio::join!(download(client, &mut check), peer);
        (check, outcome)
    }

    #[tokio::test]
    async fn distinguishes_image_from_redirect_html_and_short_body() {
        let image = [b"\xff\xd8\xff".as_slice(), &[0u8; 40], b"\xff\xd9"].concat();
        let ok = "HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: 45\r\n\r\n";
        let (check, result) = probe(ok, &image).await;
        assert_eq!(result, Ok(()));
        assert_eq!(check.media_bytes, Some(45));
        assert!(probe(ok, &image[..40]).await.1.is_err());
        assert_eq!(probe(ok, &[65; 45]).await.1, Err("media_invalid_image"));
        assert_eq!(probe("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n", b"login").await.1,
            Err("media_content_type"));
        assert_eq!(probe("HTTP/1.1 302 Found\r\nLocation: /login\r\n\r\n", b"").await.1,
            Err("media_http_status"));
    }
}
