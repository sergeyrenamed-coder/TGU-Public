//! NVIDIA uses the current user's Windows network settings independently of
//! the RNMD data path. Never try an alternate route after an HTTP rejection.
use std::time::Duration;

const LIMIT: usize = 64 * 1024;
const TIMEOUT: Duration = Duration::from_secs(20);
const TIMEOUT_ERROR: &str = "Нет ответа NVIDIA за 20 секунд.";
const OVERSIZE: &str = "Ответ NVIDIA превысил 64 КБ.";
const PATH: &str = "/v1/chat/completions";

fn status(code: u32) -> Result<(), String> {
    let message = match code {
        200 => return Ok(()),
        300..=399 => "Перенаправление отклонено. Ключ не передан другому узлу.",
        401 | 403 => "Проверь ключ NVIDIA и доступ к модели.",
        400 | 404 | 422 => "Проверь идентификатор и совместимость модели в NVIDIA.",
        407 => "Системный прокси требует авторизации. Проверь параметры Windows.",
        429 => "Достигнут лимит запросов или квоты NVIDIA.",
        451 => "Доступ ограничен по правовым основаниям. Ответ мог прийти от сервиса или посредника. Проверь доступность NVIDIA API для своей сети и региона.",
        _ => "Запрос к NVIDIA не выполнен.",
    };
    Err(format!("NVIDIA · HTTP {code}. {message}"))
}

pub async fn post(key: String, data: serde_json::Value) -> Result<Vec<u8>, String> {
    if key.is_empty() || key.len() > 1024 || !key.bytes().all(|c| c.is_ascii_graphic()) {
        return Err("Повторно сохрани API-ключ NVIDIA.".into());
    }
    let body = serde_json::to_vec(&data).map_err(|_| "Не удалось создать запрос NVIDIA.")?;
    tokio::time::timeout(TIMEOUT, platform::send(key, body)).await
        .map_err(|_| TIMEOUT_ERROR.to_owned())?
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::{ffi::c_void, mem::size_of, ptr, sync::{Arc, atomic::{AtomicBool, Ordering}}};
    use windows_sys::Win32::Networking::WinHttp::*;

    struct Handle(*mut c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: every successful WinHTTP allocation has exactly one owner.
            unsafe { WinHttpCloseHandle(self.0); }
        }
    }

    fn failure(stage: &str) -> String {
        let n = std::io::Error::last_os_error().raw_os_error().unwrap_or_default() as u32;
        let detail = match n {
            ERROR_WINHTTP_TIMEOUT => "Превышено время ожидания.",
            ERROR_WINHTTP_NAME_NOT_RESOLVED => "Не удалось определить адрес сервера.",
            ERROR_WINHTTP_SECURE_FAILURE | ERROR_WINHTTP_SECURE_FAILURE_PROXY =>
                "Ошибка защищённого соединения. Проверь сертификат и время Windows.",
            ERROR_WINHTTP_BAD_AUTO_PROXY_SCRIPT | ERROR_WINHTTP_UNABLE_TO_DOWNLOAD_SCRIPT |
            ERROR_WINHTTP_AUTODETECTION_FAILED | ERROR_WINHTTP_AUTO_PROXY_SERVICE_ERROR =>
                "Ошибка автоматической настройки прокси Windows.",
            ERROR_WINHTTP_CANNOT_CONNECT | ERROR_WINHTTP_CONNECTION_ERROR =>
                "Не удалось подключиться. Проверь сеть и настройки прокси Windows.",
            _ => "Ошибка системного сетевого клиента.",
        };
        format!("NVIDIA · WinHTTP {n} · {stage}. {detail}")
    }

    fn check(result: i32, stage: &str) -> Result<(), String> {
        if result == 0 { Err(failure(stage)) } else { Ok(()) }
    }
    fn handle(raw: *mut c_void, stage: &str) -> Result<Handle, String> {
        if raw.is_null() { Err(failure(stage)) } else { Ok(Handle(raw)) }
    }
    fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

    struct Request {
        // Fields drop in declaration order, child before parent.
        request: Handle, _connection: Handle, _session: Handle,
    }

    impl Request {
        fn nvidia() -> Result<Self, String> {
            Self::open("integrate.api.nvidia.com", INTERNET_DEFAULT_HTTPS_PORT,
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE)
        }

        fn open(host: &str, port: u16, access: WINHTTP_ACCESS_TYPE, flags: u32) -> Result<Self, String> {
            // SAFETY: synchronous handles never cross threads. All wide strings
            // are NUL-terminated and the options point to live DWORD buffers.
            unsafe {
                let session = handle(WinHttpOpen(wide(&format!("TGU-Desktop/{}", crate::RNMD_VERSION)).as_ptr(), access,
                    ptr::null(), ptr::null(), 0), "открытие сеанса")?;
                check(WinHttpSetTimeouts(session.0, 5000, 6000, 6000, 20000), "таймауты")?;
                let connection = handle(WinHttpConnect(session.0, wide(host).as_ptr(), port, 0), "подключение")?;
                let request = handle(WinHttpOpenRequest(connection.0, wide("POST").as_ptr(),
                    wide(PATH).as_ptr(), ptr::null(), ptr::null(), ptr::null(), flags), "создание запроса")?;
                let disabled: u32 = WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS;
                check(WinHttpSetOption(request.0, WINHTTP_OPTION_DISABLE_FEATURE,
                    ptr::addr_of!(disabled).cast(), size_of::<u32>() as u32), "запрет перенаправлений")?;
                Ok(Self { request, _connection: connection, _session: session })
            }
        }

        fn execute(&self, key: &str, body: &[u8], cancelled: &AtomicBool) -> Result<Vec<u8>, String> {
            let headers = wide(&format!("Content-Type: application/json\r\nAccept: application/json\r\nAuthorization: Bearer {key}\r\n"));
            let size = u32::try_from(body.len()).map_err(|_| "Слишком большой запрос NVIDIA.")?;
            let active = || if cancelled.load(Ordering::Acquire) { Err("Запрос отменён.") } else { Ok(()) };
            let h = self.request.0;
            // SAFETY: headers and body live until after ReceiveResponse. Output
            // buffers are sized in bytes, all operations use synchronous mode.
            unsafe {
                active()?;
                check(WinHttpSendRequest(h, headers.as_ptr(), (headers.len()-1) as u32,
                    body.as_ptr().cast(), size, size, 0), "отправка")?;
                active()?;
                check(WinHttpReceiveResponse(h, ptr::null_mut()), "получение ответа")?;
                let mut code = 0u32;
                let mut len = size_of::<u32>() as u32;
                check(WinHttpQueryHeaders(h, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                    ptr::null(), ptr::addr_of_mut!(code).cast(), &mut len, ptr::null_mut()), "статус")?;
                status(code)?;
                let mut bytes = Vec::new();
                let mut chunk = [0u8; 8192];
                loop {
                    active()?;
                    let mut n = 0u32;
                    check(WinHttpReadData(h, chunk.as_mut_ptr().cast(), chunk.len() as u32, &mut n), "чтение")?;
                    if n == 0 { return Ok(bytes); }
                    if bytes.len() + n as usize > LIMIT { return Err(OVERSIZE.into()); }
                    bytes.extend_from_slice(&chunk[..n as usize]);
                }
            }
        }
    }

    struct Cancel(Arc<AtomicBool>);
    impl Drop for Cancel {
        fn drop(&mut self) { self.0.store(true, Ordering::Release); }
    }

    pub(super) async fn send(key: String, body: Vec<u8>) -> Result<Vec<u8>, String> {
        // Dropping the outer future prevents queued work and further I/O. Any
        // in-progress synchronous operation finishes on its own bounded timeout.
        let guard = Cancel(Arc::new(AtomicBool::new(false)));
        let cancelled = guard.0.clone();
        tokio::task::spawn_blocking(move || {
            Request::nvidia()?.execute(&key, &body, &cancelled)
        }).await.map_err(|_| "Системный запрос NVIDIA прерван.".to_string())?
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{io::{Read, Write}, net::TcpListener};
        #[test]
        fn system_session_opens_without_sending_or_loading_a_key() {
            let _request = Request::nvidia().unwrap();
        }

        fn local_reply(code: u32, extra: &str, payload: &[u8]) -> Result<Vec<u8>, String> {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let response = format!("HTTP/1.1 {code} Test\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n", payload.len());
            let request = Request::open("127.0.0.1", port, WINHTTP_ACCESS_TYPE_NO_PROXY, 0).unwrap();
            std::thread::scope(|scope| {
                scope.spawn(move || {
                    listener.set_nonblocking(true).unwrap();
                    let deadline = std::time::Instant::now() + Duration::from_secs(8);
                    let mut client = loop {
                        match listener.accept() {
                            Ok((stream, _)) => break stream,
                            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock
                                && std::time::Instant::now() < deadline =>
                                std::thread::sleep(Duration::from_millis(5)),
                            Err(e) => panic!("Local POST did not arrive: {e}"),
                        }
                    };
                    client.set_nonblocking(false).unwrap();
                    client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 1024];
                    while !buf.ends_with(b"\r\n\r\n{}") {
                        let n = client.read(&mut tmp).unwrap();
                        assert!(n > 0 && buf.len() < 16384);
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    let text = String::from_utf8(buf).unwrap().to_ascii_lowercase();
                    assert!(text.starts_with("post /v1/chat/completions "));
                    assert!(text.contains("authorization: bearer dummy"));
                    client.write_all(response.as_bytes()).unwrap();
                    let _ = client.write_all(payload);
                });
                request.execute("dummy", b"{}", &AtomicBool::new(false))
            })
        }
        #[test]
        fn native_post_keeps_body_and_rejects_redirects_and_legal_block() {
            assert_eq!(local_reply(200, "", b"{}").unwrap(), b"{}");
            let err = local_reply(451, "", b"secret error page").unwrap_err();
            assert!(err.contains("451") && !err.contains("secret") && !err.contains("dummy"));
            let redirect = local_reply(302, "Location: /other\r\n", b"").unwrap_err();
            assert!(redirect.contains("302"));
            assert!(local_reply(200, "", &vec![0u8; LIMIT + 1]).unwrap_err().contains("64"));
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;
    pub(super) async fn send(key: String, body: Vec<u8>) -> Result<Vec<u8>, String> {
        let client = reqwest::Client::builder().https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(6)).timeout(TIMEOUT)
            .build().map_err(|_| "Не удалось создать клиент NVIDIA.")?;
        let mut response = client.post(format!("https://integrate.api.nvidia.com{PATH}"))
            .bearer_auth(key).header("Content-Type","application/json").body(body).send().await
            .map_err(|_| "Ошибка подключения к NVIDIA.")?;
        status(response.status().as_u16().into())?;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| "Не удалось прочитать ответ NVIDIA.")? {
            if bytes.len() + chunk.len() > LIMIT { return Err(OVERSIZE.into()); }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separates_legal_restrictions_from_credentials_and_proxy_auth() {
        assert!(status(451).unwrap_err().contains("правовым"));
        assert!(status(401).unwrap_err().contains("ключ"));
        assert!(status(407).unwrap_err().contains("прокси"));
        assert!(status(429).unwrap_err().contains("лимит"));
    }
    #[tokio::test]
    async fn rejects_invalid_credentials_before_opening_a_request() {
        assert!(post("a\r\nb".into(), serde_json::json!({})).await.unwrap_err().contains("ключ"));
    }
}
