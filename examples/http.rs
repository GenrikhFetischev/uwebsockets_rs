use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use uwebsockets_rs::app::App;
use uwebsockets_rs::http_request::HttpRequest;
use uwebsockets_rs::http_response::HttpResponse;
use uwebsockets_rs::listen_socket::ListenSocket;
use uwebsockets_rs::us_socket_context_options::UsSocketContextOptions;
use uwebsockets_rs::uws_loop::get_loop;

thread_local! {
    static PENDING_RESPONSES: RefCell<HashMap<u64, HttpResponse>> = RefCell::new(HashMap::new());
}

static NEXT_REQ_ID: AtomicU64 = AtomicU64::new(1);

fn main() {
    let config = UsSocketContextOptions {
        key_file_name: None,
        cert_file_name: None,
        passphrase: None,
        dh_params_file_name: None,
        ca_file_name: None,
        ssl_ciphers: None,
        ssl_prefer_low_memory_usage: None,
    };

    App::new(config)
        .get("/get", |res: HttpResponse, req| {
            println!("{:?}", req.get_full_url());
            let headers = req.get_headers();
            println!("Headers");
            for header in headers {
                println!("{header:#?}");
            }

            let header = req.get_header("host");
            println!("HOST: {header:#?}");
            let query = req.get_query("a");
            println!("query: {query:#?}");

            res.end(Some("Some response".as_bytes()), true);
        })
        .post("/long", body)
        .get("/async", async_http_handler)
        .listen(3001, None::<fn(ListenSocket)>)
        .run();
}

fn body(mut res: HttpResponse, req: HttpRequest) {
    let req_id = NEXT_REQ_ID.fetch_add(1, Ordering::Relaxed);

    res.on_aborted(move || {
        println!("ABORTED");
        PENDING_RESPONSES.with(|pending| {
            pending.borrow_mut().remove(&req_id);
        });
    });

    res.on_writable(|a| {
        println!("Writable: {a}");
        true
    });

    let content_type = req
        .get_header("content-type")
        .and_then(Result::ok)
        .unwrap_or("unknown")
        .to_string();

    res.on_data(move |data, end| {
        let data_len = data.len();

        if &content_type == "application/json" {
            let data_str = std::str::from_utf8(data).unwrap_or("failed to parse as utf8");
            println!("{data_str:#?}");
        } else {
            println!("{data_len}, end: {end}");
        }

        if end {
            let pending_res = PENDING_RESPONSES.with(|pending| pending.borrow_mut().remove(&req_id));
            if let Some(res) = pending_res {
                res.end(Some("Got it".as_bytes()), true);
            }
        }
    });

    PENDING_RESPONSES.with(|pending| {
        pending.borrow_mut().insert(req_id, res);
    });
}

fn async_http_handler(mut res: HttpResponse, _: HttpRequest) {
    let req_id = NEXT_REQ_ID.fetch_add(1, Ordering::Relaxed);
    let uws_loop = get_loop();

    res.on_aborted(move || {
        PENDING_RESPONSES.with(|pending| {
            pending.borrow_mut().remove(&req_id);
        });
    });

    PENDING_RESPONSES.with(|pending| {
        pending.borrow_mut().insert(req_id, res);
    });

    thread::spawn(move || {
        thread::sleep(Duration::from_secs(1));
        uws_loop.defer(move || {
            let pending_res = PENDING_RESPONSES.with(|pending| pending.borrow_mut().remove(&req_id));
            if let Some(res) = pending_res {
                println!("Answering");
                res.end(Some("result".as_bytes()), true);
            } else {
                println!("Request is aborted, will not answer");
            }
        });
    });
}
