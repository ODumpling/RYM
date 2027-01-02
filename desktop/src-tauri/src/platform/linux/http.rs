//! The requests of `cloud/http.rs`, with the client that the updater of Tauri uses too.

use std::error::Error;
use std::sync::mpsc::Sender;
use std::time::Duration;

use reqwest::header::{ACCEPT_LANGUAGE, CONTENT_TYPE};
use reqwest::{Client, redirect, retry};
use tauri::async_runtime::{self, JoinHandle};

use crate::cloud::http::{Failure, Reply};

/// Dropping it closes the connection.
pub struct Request {
    ready: Option<Ready>,
    running: Option<JoinHandle<()>>,
}

struct Ready {
    client: Client,
    request: reqwest::Request,
    done: Sender<Result<Reply, Failure>>,
}

impl Request {
    /// A `POST` with the JSON, or a `GET` without one. Nothing is sent before `start`.
    pub fn new(
        url: &str,
        headers: &[(&str, &str)],
        json: Option<Vec<u8>>,
        patience: Duration,
        done: Sender<Result<Reply, Failure>>,
    ) -> Option<Self> {
        // The updater has the same one, and only the first counts.
        #[expect(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let client = Client::builder()
            .user_agent("RYM")
            // Another host must get neither the key nor the text. The redirect becomes the reply.
            .redirect(redirect::Policy::none())
            .retry(retry::never())
            .timeout(patience)
            .build()
            .ok()?;
        let request = match json {
            Some(json) => client
                .post(url)
                .header(CONTENT_TYPE, "application/json")
                .body(json),
            None => client.get(url),
        };
        let request = request.header(ACCEPT_LANGUAGE, "*");
        let request = (headers.iter()).fold(request, |request, (name, value)| {
            request.header(*name, *value)
        });
        Some(Self {
            ready: Some(Ready {
                client,
                request: request.build().ok()?,
                done,
            }),
            running: None,
        })
    }

    pub fn start(&mut self) {
        let Some(Ready {
            client,
            request,
            done,
        }) = self.ready.take()
        else {
            return;
        };
        self.running = Some(async_runtime::spawn(async move {
            let reply = async {
                let reply = client.execute(request).await?;
                Ok(Reply {
                    status: reply.status().as_u16(),
                    body: reply.bytes().await?.into(),
                })
            };
            let _ = done.send(reply.await.map_err(failure));
        }));
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        if let Some(running) = &self.running {
            running.abort();
        }
    }
}

fn failure(error: reqwest::Error) -> Failure {
    if error.is_timeout() {
        Failure::TimedOut
    } else if is_tls(&error) {
        Failure::Insecure
    } else if error.is_connect() {
        Failure::Unreachable
    } else {
        Failure::Broken
    }
}

/// Whether TLS is the reason, or the reason of that, and so on.
fn is_tls(error: &(dyn Error + 'static)) -> bool {
    // An error of input and output can hold that of TLS, and has it in no other way.
    let inner = error.downcast_ref::<std::io::Error>();
    let inner = inner.and_then(|error| error.get_ref());
    error.is::<rustls::Error>()
        || inner.is_some_and(|error| error.is::<rustls::Error>())
        || error.source().is_some_and(is_tls)
}
