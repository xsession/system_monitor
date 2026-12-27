//! Entry points for the Android app (see android/). The app starts the server,
//! shows the dashboard in a WebView and pushes in what only Java may read.

use std::path::PathBuf;
use std::sync::OnceLock;

use jni::EnvUnowned;
use jni::objects::{JClass, JString};
use jni::sys::jint;

use crate::config::Config;
use crate::hub::Hub;
use crate::server::{self, Options};

/// Port of the running server; 0 if it could not start.
static PORT: OnceLock<u16> = OnceLock::new();

fn start(folder: PathBuf, token: String) -> u16 {
    let config = Config { data_dir: folder, ..Config::default() };
    let hub = Hub::new(config);
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        hub.keep_history();
        hub.start();
        let Ok(runtime) = tokio::runtime::Runtime::new() else { return };
        // Any app on the phone can reach loopback, hence the token.
        let options = Options { address: [127, 0, 0, 1].into(), port: 0, token: Some(token) };
        let ready = move |a: std::net::SocketAddr| {
            let _ = send.send(a.port());
        };
        if let Err(e) = runtime.block_on(server::serve(hub, options, ready, std::future::pending())) {
            eprintln!("Server stopped: {e:#}");
        }
    });
    receive.recv_timeout(std::time::Duration::from_secs(30)).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_xsession_systemmonitor_Core_start<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
    folder: JString<'a>,
    token: JString<'a>,
) -> jint {
    env.with_env(|env| -> jni::errors::Result<jint> {
        let (folder, token) = (folder.try_to_string(env)?, token.try_to_string(env)?);
        Ok(jint::from(*PORT.get_or_init(|| start(folder.into(), token))))
    })
    .resolve::<jni::errors::LogErrorAndDefault>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_xsession_systemmonitor_Core_push<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
    json: JString<'a>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let json = json.try_to_string(env)?;
        if let Err(e) = crate::providers::external::push(&json) {
            eprintln!("Ignoring readings from the app: {e:#}");
        }
        Ok(())
    })
    .resolve::<jni::errors::LogErrorAndDefault>()
}
