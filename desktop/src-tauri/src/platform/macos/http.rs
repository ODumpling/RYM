//! The requests of `cloud/http.rs`, with `NSURLSession`.

use std::sync::mpsc::Sender;
use std::time::Duration;

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, define_class, msg_send};
use objc2_foundation::{
    NSData, NSError, NSHTTPURLResponse, NSMutableURLRequest, NSString, NSURL, NSURLErrorCancelled,
    NSURLErrorCannotConnectToHost, NSURLErrorCannotFindHost, NSURLErrorDNSLookupFailed,
    NSURLErrorNotConnectedToInternet, NSURLErrorSecureConnectionFailed, NSURLErrorTimedOut,
    NSURLRequest, NSURLRequestCachePolicy, NSURLResponse, NSURLSession, NSURLSessionConfiguration,
    NSURLSessionDataTask, NSURLSessionDelegate, NSURLSessionTask, NSURLSessionTaskDelegate,
};

use crate::cloud::http::{Failure, Reply};

/// Dropping it closes the connection.
pub struct Request {
    session: Retained<NSURLSession>,
    task: Retained<NSURLSessionDataTask>,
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
        let request = request(url, headers, json)?;
        let session = session(patience);
        let done = RcBlock::new(
            move |body: *mut NSData, response: *mut NSURLResponse, error: *mut NSError| {
                // Null, or alive until the block returns.
                let (body, response, error) =
                    unsafe { (body.as_ref(), response.as_ref(), error.as_ref()) };
                let response = response.and_then(|it| it.downcast_ref::<NSHTTPURLResponse>());
                let _ = done.send(match (response, error) {
                    (_, Some(error)) => Err(failure(error)),
                    (Some(response), None) => Ok(Reply {
                        status: response.statusCode().try_into().unwrap_or_default(),
                        body: body.map(NSData::to_vec).unwrap_or_default(),
                    }),
                    (None, None) => Err(Failure::Broken),
                });
            },
        );
        let task = unsafe { session.dataTaskWithRequest_completionHandler(&request, &done) };
        Some(Self { session, task })
    }

    pub fn start(&mut self) {
        self.task.resume();
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        // The session keeps its delegate until then.
        self.session.invalidateAndCancel();
    }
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
    headers: &[(&str, &str)],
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
