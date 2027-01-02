//! One HTTPS request at a time, with the certificates and the proxy that macOS uses.
//!
//! It keeps nothing on the disk, follows no redirect, sends nothing twice and logs nothing.

use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, define_class, msg_send};
use objc2_foundation::{
    NSData, NSError, NSHTTPURLResponse, NSMutableURLRequest, NSString, NSURL, NSURLErrorCancelled,
    NSURLErrorCannotConnectToHost, NSURLErrorCannotFindHost, NSURLErrorDNSLookupFailed,
    NSURLErrorNotConnectedToInternet, NSURLErrorSecureConnectionFailed, NSURLErrorTimedOut,
    NSURLRequest, NSURLRequestCachePolicy, NSURLResponse, NSURLSession, NSURLSessionConfiguration,
    NSURLSessionDelegate, NSURLSessionTask, NSURLSessionTaskDelegate,
};

/// How soon a cancelled request ends.
const PATIENCE: Duration = Duration::from_millis(20);

pub struct Reply {
    pub status: isize,
    pub body: Vec<u8>,
}

/// Without a detail, because the error of macOS can hold the URL and more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Cancelled,
    TimedOut,
    /// There was no connection, so nothing was sent.
    Unreachable,
    /// The certificate is not one that macOS trusts for this host.
    Insecure,
    /// The connection broke. The server can have received the request.
    Broken,
}

/// Sends a `POST` with the JSON, or a `GET` without one, if `may_send` says so when all is ready. It
/// waits until there is a reply, but not longer than `patience` and not after `cancelled`.
pub fn send(
    url: &str,
    headers: &[(&str, String)],
    json: Option<Vec<u8>>,
    patience: Duration,
    may_send: impl FnOnce() -> bool,
    cancelled: impl Fn() -> bool,
) -> Result<Reply, Failure> {
    let deadline = Instant::now() + patience;
    let session = session(patience);
    let (sender, reply) = channel();
    let done = RcBlock::new(
        move |body: *mut NSData, response: *mut NSURLResponse, error: *mut NSError| {
            // Null, or alive until the block returns.
            let (body, response, error) =
                unsafe { (body.as_ref(), response.as_ref(), error.as_ref()) };
            let response = response.and_then(|it| it.downcast_ref::<NSHTTPURLResponse>());
            let _ = sender.send(match (response, error) {
                (_, Some(error)) => Err(failure(error)),
                (Some(response), None) => Ok(Reply {
                    status: response.statusCode(),
                    body: body.map(NSData::to_vec).unwrap_or_default(),
                }),
                (None, None) => Err(Failure::Broken),
            });
        },
    );
    let request = request(url, headers, json).ok_or(Failure::Unreachable)?;
    let task = unsafe { session.dataTaskWithRequest_completionHandler(&request, &done) };
    // The first request of an app takes macOS tens of milliseconds to prepare.
    if !may_send() || cancelled() {
        session.invalidateAndCancel();
        return Err(Failure::Cancelled);
    }
    task.resume();
    let reply = loop {
        match reply.recv_timeout(PATIENCE) {
            Ok(reply) => break reply,
            Err(RecvTimeoutError::Disconnected) => break Err(Failure::Broken),
            Err(RecvTimeoutError::Timeout) if cancelled() => break Err(Failure::Cancelled),
            Err(RecvTimeoutError::Timeout) if Instant::now() >= deadline => {
                break Err(Failure::TimedOut);
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    };
    // Closes the connection. The session keeps its delegate until then.
    session.invalidateAndCancel();
    reply
}

fn session(patience: Duration) -> Retained<NSURLSession> {
    // Ephemeral still has a cache, cookies and credentials, but in memory.
    let settings = NSURLSessionConfiguration::ephemeralSessionConfiguration();
    settings.setURLCache(None);
    settings.setHTTPCookieStorage(None);
    settings.setHTTPShouldSetCookies(false);
    settings.setURLCredentialStorage(None);
    settings.setRequestCachePolicy(NSURLRequestCachePolicy::ReloadIgnoringLocalCacheData);
    settings.setWaitsForConnectivity(false);
    settings.setTimeoutIntervalForRequest(patience.as_secs_f64());
    settings.setTimeoutIntervalForResource(patience.as_secs_f64());
    let delegate = Delegate::new();
    unsafe {
        NSURLSession::sessionWithConfiguration_delegate_delegateQueue(
            &settings,
            Some(ProtocolObject::from_ref(&*delegate)),
            None,
        )
    }
}

fn request(
    url: &str,
    headers: &[(&str, String)],
    json: Option<Vec<u8>>,
) -> Option<Retained<NSMutableURLRequest>> {
    let url = NSURL::URLWithString(&NSString::from_str(url))?;
    let request = NSMutableURLRequest::requestWithURL(&url);
    let set = |name: &str, value: &str| {
        let (name, value) = (NSString::from_str(name), NSString::from_str(value));
        request.setValue_forHTTPHeaderField(Some(&value), &name);
    };
    // macOS would tell its version and the languages of the user.
    set("User-Agent", "RYM");
    set("Accept-Language", "*");
    for (name, value) in headers {
        set(name, value);
    }
    if let Some(json) = json {
        request.setHTTPMethod(&NSString::from_str("POST"));
        set("Content-Type", "application/json");
        request.setHTTPBody(Some(&NSData::from_vec(json)));
    }
    Some(request)
}

#[allow(non_upper_case_globals)]
fn failure(error: &NSError) -> Failure {
    match error.code() {
        NSURLErrorCancelled => Failure::Cancelled,
        NSURLErrorTimedOut => Failure::TimedOut,
        NSURLErrorNotConnectedToInternet
        | NSURLErrorCannotFindHost
        | NSURLErrorDNSLookupFailed
        | NSURLErrorCannotConnectToHost => Failure::Unreachable,
        // The codes for TLS go down to `NSURLErrorClientCertificateRequired`.
        -1206..=NSURLErrorSecureConnectionFailed => Failure::Insecure,
        _ => Failure::Broken,
    }
}

define_class!(
    // SAFETY: NSObject has no requirements for subclasses, and this one has no `Drop`.
    #[unsafe(super(NSObject))]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}
    unsafe impl NSURLSessionDelegate for Delegate {}

    unsafe impl NSURLSessionTaskDelegate for Delegate {
        /// Another host must get neither the key nor the text. The redirect becomes the reply.
        #[unsafe(method(URLSession:task:willPerformHTTPRedirection:newRequest:completionHandler:))]
        fn redirect(
            &self,
            _: &NSURLSession,
            _: &NSURLSessionTask,
            _: &NSHTTPURLResponse,
            _: &NSURLRequest,
            follow: &DynBlock<dyn Fn(*mut NSURLRequest)>,
        ) {
            follow.call((std::ptr::null_mut(),));
        }
    }
);

impl Delegate {
    fn new() -> Retained<Self> {
        let this = Self::alloc().set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}
