//! The dashboard and its JSON API.

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use axum::Router;
use axum::extract::{DefaultBodyLimit, Json, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::ai::assistant::Assistant;
use crate::ai::llm::Change;
use crate::ai::mcp;
use crate::ai::tools::Bench;
use crate::alerts::Rule;
use crate::control;
use crate::disks::{files, parts, startup, stick, surface};
use crate::export::{self, Format, Table};
use crate::hub::Hub;
use crate::memory;
use crate::network::View;
use crate::project::{self, Project};
use crate::stress::{self, Plan, Runner};
use crate::tuning::Tuning;
use crate::usage::Measure;

struct App {
    hub: Arc<Hub>,
    runner: Arc<Runner>,
    token: Option<String>,
    local_only: bool,
    bench: Arc<Bench>,
    assistant: Arc<Assistant>,
}

type Shared = State<Arc<App>>;

/// Any failure the user can act on becomes a 400 with a readable message.
struct Error(anyhow::Error);

impl<E: Into<anyhow::Error>> From<E> for Error {
    fn from(e: E) -> Self {
        Self(e.into())
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (StatusCode::BAD_REQUEST, Json(json!({ "error": format!("{:#}", self.0) }))).into_response()
    }
}

type Reply = Result<Json<Value>, Error>;

/// Run slow or blocking work off the async threads.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, Error> {
    Ok(tokio::task::spawn_blocking(f).await?)
}

pub struct Options {
    pub address: IpAddr,
    pub port: u16,
    pub token: Option<String>,
}

/// The token of a monitor that runs as root without one of its own. Every user of the PC can
/// reach the dashboard, and would get root's reach through it. Only root can read the file.
#[cfg(unix)]
pub fn root_token(folder: &std::path::Path) -> Result<(String, PathBuf)> {
    use std::io::{Read, Write};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let path = folder.join("token");
    // SAFETY: geteuid has no preconditions.
    let own = unsafe { libc::geteuid() };
    if let Ok(m) = std::fs::symlink_metadata(&path) {
        // What others could read or write is no secret.
        if m.is_file() && m.uid() == own && m.mode() & 0o077 == 0 {
            let token = std::fs::read_to_string(&path)?.trim().to_string();
            if token.len() >= 8 {
                return Ok((token, path));
            }
        }
        std::fs::remove_file(&path)?;
    }
    let mut bytes = [0; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    std::fs::create_dir_all(folder)?;
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
    writeln!(file, "{token}")?;
    Ok((token, path))
}

impl Options {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.address.is_loopback() || self.token.as_ref().is_some_and(|t| t.len() >= 8),
            "listening on the network needs --token with at least 8 characters, so that not everyone nearby can control this PC"
        );
        Ok(())
    }
}

/// Serve until `stop` completes. `ready` receives the address in use.
pub async fn serve(
    hub: Arc<Hub>,
    options: Options,
    ready: impl FnOnce(SocketAddr),
    stop: impl Future<Output = ()> + Send + 'static,
) -> Result<()> {
    options.validate()?;
    let address = SocketAddr::new(options.address, options.port);
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .with_context(|| format!("could not listen on {address}; is System Monitor already running?"))?;
    let runner = Runner::new(hub.clone());
    let app = router(hub, runner.clone(), options);
    ready(listener.local_addr()?);
    axum::serve(listener, app).with_graceful_shutdown(stop).await?;
    runner.cancel();
    Ok(())
}

fn router(hub: Arc<Hub>, runner: Arc<Runner>, options: Options) -> Router {
    let bench = Arc::new(Bench::new(hub.clone(), runner.clone()));
    let app = Arc::new(App {
        assistant: Assistant::new(bench.clone()),
        bench,
        hub,
        runner,
        token: options.token,
        local_only: options.address.is_loopback(),
    });
    let file = |body: &'static [u8], mime: &'static str| {
        get(move || async move { ([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "no-cache")], body) })
    };
    let page = |body: &'static str, mime| file(body.as_bytes(), mime);
    let api = Router::new()
        .route("/api/snapshot", get(snapshot))
        .route("/api/history", post(history))
        .route("/api/export", post(export_history))
        .route("/api/programs", get(programs))
        .route("/api/programs/usage", get(program_usage))
        .route("/api/programs/end", post(end_program))
        .route("/api/memory", get(memory_map))
        .route("/api/memory/unload", post(unload))
        .route("/api/network", get(network))
        .route("/api/network/expected", post(expect))
        .route("/api/health", get(health))
        .route("/api/disks", get(disks))
        .route("/api/disks/drives", get(drives))
        .route("/api/disks/folder", get(disk_folder))
        .route("/api/disks/trend", get(disk_trend))
        .route("/api/disks/file", get(about_file).delete(delete_file))
        .route("/api/disks/file/open", post(open_file))
        .route("/api/disks/measure", post(measure_folder))
        .route("/api/disks/scan", post(scan_disk).delete(stop_scan))
        .route("/api/disks/daily", post(measure_daily))
        .route("/api/partitions", get(partitions))
        .route("/api/partitions/now", get(partitions_now))
        .route("/api/partitions/preview", post(partitions_preview))
        .route("/api/partitions/apply", post(partitions_apply).delete(partitions_stop))
        .route("/api/partitions/search", post(partitions_search))
        .route("/api/partitions/image", post(partitions_image))
        .route("/api/system", get(system_view))
        .route("/api/system/log", get(system_log))
        .route("/api/system/services", get(system_services))
        .route("/api/system/service", get(system_service))
        .route("/api/system/tree", get(system_tree))
        .route("/api/system/file", get(system_file))
        .route("/api/system/plan", post(system_plan))
        .route("/api/system/change", post(system_change))
        .route("/api/system/undo", post(system_undo))
        .route("/api/project", get(project_view).post(project_open).delete(project_close))
        .route("/api/project/check", post(project_check))
        .route("/api/project/export", post(project_export))
        .route("/api/project/measure", post(project_measure))
        .route("/api/startup", get(startup_view).post(startup_apply))
        .route("/api/startup/preview", post(startup_preview))
        .route("/api/partitions/files", get(partitions_files))
        .route("/api/partitions/inspect", post(partitions_inspect))
        .route("/api/partitions/mount", post(partitions_mount))
        .route("/api/partitions/saved", get(partitions_saved))
        .route("/api/disks/surface", post(check_surface).delete(stop_surface))
        .route("/api/updates", post(updates))
        .route("/api/frames", post(frames).layer(DefaultBodyLimit::max(200 << 20)))
        .route("/api/notify/test", post(test_notifications))
        .route("/api/info", get(info).post(info_again))
        .route("/api/info/device", get(device))
        .route("/api/disks/filesystems", get(file_systems).post(read_drives))
        .route("/api/drivers", get(drivers))
        .route("/api/drivers/scan", post(scan_drivers))
        .route("/api/alerts", get(alerts).put(set_alerts))
        .route("/api/log/start", post(start_log))
        .route("/api/log/stop", post(stop_log))
        .route("/api/stats/reset", post(reset))
        .route("/api/tests", get(tests))
        .route("/api/tests/start", post(start_tests))
        .route("/api/tests/stop", post(stop_tests))
        .route("/api/tuning", get(tuning).put(set_tuning))
        .route("/api/schedules", get(plans).put(set_plans))
        .route("/api/report", get(system_report))
        .route("/api/reports", get(reports))
        .route("/api/reports/export", post(export_reports))
        .route("/api/reports/{id}", delete(delete_report).get(report))
        .route("/api/ai", get(chat).delete(new_chat))
        .route("/api/ai/send", post(send))
        .route("/api/ai/stop", post(stop_answer))
        .route("/api/ai/allow", post(allow))
        .route("/api/ai/steps/{at}", get(step))
        .route("/api/ai/settings", get(ai_settings).put(set_ai_settings))
        .route("/api/ai/servers", get(model_servers))
        .route("/api/ai/models", post(models))
        .route("/api/ai/test", post(test_model))
        .route("/api/ai/tool", post(tool))
        .route("/mcp", post(mcp_message))
        .route("/metrics", get(metrics))
        .route_layer(middleware::from_fn_with_state(app.clone(), authorise));
    Router::new()
        .route("/", page(include_str!("../web/index.html"), "text/html; charset=utf-8"))
        .route("/app.js", page(include_str!("../web/app.js"), "text/javascript; charset=utf-8"))
        .route("/ui.js", page(include_str!("../web/ui.js"), "text/javascript; charset=utf-8"))
        .route("/usage.js", page(include_str!("../web/usage.js"), "text/javascript; charset=utf-8"))
        .route("/memory.js", page(include_str!("../web/memory.js"), "text/javascript; charset=utf-8"))
        .route("/quick.js", page(include_str!("../web/quick.js"), "text/javascript; charset=utf-8"))
        .route("/disks.js", page(include_str!("../web/disks.js"), "text/javascript; charset=utf-8"))
        .route("/parts.js", page(include_str!("../web/parts.js"), "text/javascript; charset=utf-8"))
        .route("/stick.js", page(include_str!("../web/stick.js"), "text/javascript; charset=utf-8"))
        .route("/startup.js", page(include_str!("../web/startup.js"), "text/javascript; charset=utf-8"))
        .route("/system.js", page(include_str!("../web/system.js"), "text/javascript; charset=utf-8"))
        .route("/project.js", page(include_str!("../web/project.js"), "text/javascript; charset=utf-8"))
        .route("/hardware.js", page(include_str!("../web/hardware.js"), "text/javascript; charset=utf-8"))
        .route("/assistant.js", page(include_str!("../web/assistant.js"), "text/javascript; charset=utf-8"))
        .route("/chart.js", page(include_str!("../web/chart.js"), "text/javascript; charset=utf-8"))
        .route("/style.css", page(include_str!("../web/style.css"), "text/css; charset=utf-8"))
        .route("/icon.svg", page(include_str!("../web/icon.svg"), "image/svg+xml"))
        .route("/manifest.json", page(include_str!("../web/manifest.json"), "application/manifest+json"))
        .route("/icon-192.png", file(include_bytes!("../web/icon-192.png"), "image/png"))
        .route("/icon-512.png", file(include_bytes!("../web/icon-512.png"), "image/png"))
        .merge(api)
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app)
}

fn host_is_local(headers: &HeaderMap) -> bool {
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    let name = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host.split(':').next().unwrap_or(""),
    };
    matches!(name, "localhost" | "127.0.0.1" | "::1")
}

/// Keep web pages from reaching the monitor through the user's browser.
async fn guard(State(app): Shared, request: Request, next: Next) -> Response {
    // A foreign host name on a loopback server means DNS rebinding.
    if app.local_only && !host_is_local(request.headers()) {
        return (StatusCode::FORBIDDEN, "unexpected host name").into_response();
    }
    // Browsers only let other sites send this header after asking, and we never agree.
    let changes = !matches!(*request.method(), Method::GET | Method::HEAD);
    if changes && !request.headers().contains_key("x-system-monitor") {
        return (StatusCode::FORBIDDEN, "missing X-System-Monitor header").into_response();
    }
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'self'; img-src 'self' blob: data:; style-src 'self' 'unsafe-inline'"),
    );
    response
}

async fn authorise(State(app): Shared, request: Request, next: Next) -> Response {
    if let Some(token) = &app.token {
        let given = request.headers().get(header::AUTHORIZATION).and_then(|h| h.to_str().ok());
        let given = given.and_then(|h| h.strip_prefix("Bearer ")).unwrap_or("");
        // Compare every byte, so timing says nothing about the token.
        let same = given.len() == token.len() && given.bytes().zip(token.bytes()).fold(0, |d, (a, b)| d | (a ^ b)) == 0;
        if !same {
            return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "wrong or missing token" }))).into_response();
        }
    }
    next.run(request).await
}

async fn network(State(app): Shared) -> Json<View> {
    Json(app.hub.watcher().map(|w| w.view()).unwrap_or_default())
}

#[derive(Deserialize)]
struct Expect {
    key: String,
    expected: bool,
}

async fn expect(State(app): Shared, Json(e): Json<Expect>) -> Reply {
    let watcher = app.hub.watcher().context("the network watch is off")?;
    watcher.expect(&e.key, e.expected)?;
    Ok(Json(json!({})))
}

async fn disks(State(app): Shared) -> Reply {
    let deletes = app.hub.config.delete_files;
    // Windows open on this PC, so they are no use to someone on another device.
    let here = app.local_only && !cfg!(target_os = "android");
    let mut v = blocking(move || app.hub.disks.state(app.hub.archive())).await?;
    v["may"] = json!({ "delete": deletes, "trash": !cfg!(target_os = "android"), "open": here });
    Ok(Json(v))
}

/// The physical drives, and what the last search for bad sectors said of each.
async fn drives(State(app): Shared) -> Reply {
    let list = move || json!({ "drives": surface::drives(), "past": app.hub.disks.surface.past() });
    Ok(Json(blocking(list).await?))
}

#[derive(Deserialize)]
struct Place {
    root: PathBuf,
    /// Names below the root, joined with "/".
    #[serde(default)]
    at: String,
    /// Compare with the scan of this time.
    since: Option<u64>,
}

async fn disk_folder(State(app): Shared, Query(p): Query<Place>) -> Reply {
    Ok(Json(blocking(move || app.hub.disks.look(&p.root, &p.at, p.since)).await??))
}

async fn disk_trend(State(app): Shared, Query(p): Query<Place>) -> Reply {
    Ok(Json(blocking(move || app.hub.disks.trend(&p.root, &p.at)).await??))
}

/// What a file or folder of a scan is now, and whether it may be deleted.
async fn about_file(State(app): Shared, Query(p): Query<Place>) -> Reply {
    Ok(Json(serde_json::to_value(blocking(move || app.hub.disks.about(&p.root, &p.at)).await??)?))
}

/// Delete a file or folder. Only the dashboard asks for this, after a question.
async fn delete_file(State(app): Shared, Json(d): Json<files::Delete>) -> Reply {
    let on = app.hub.config.delete_files;
    ensure_that(on, "deleting files is switched off in the settings (delete_files)")?;
    blocking(move || app.hub.disks.delete(&d)).await??;
    Ok(Json(json!({})))
}

fn ensure_that(yes: bool, why: &'static str) -> Result<()> {
    ensure!(yes, why);
    Ok(())
}

#[derive(Deserialize)]
struct Open {
    root: PathBuf,
    #[serde(default)]
    at: String,
    /// Show it in its folder instead.
    #[serde(default)]
    reveal: bool,
}

async fn open_file(State(app): Shared, Json(o): Json<Open>) -> Reply {
    ensure_that(app.local_only, "the window would open on the PC that is monitored, not here")?;
    let run = move || {
        let path = app.hub.disks.path(&o.root, &o.at)?;
        if o.reveal { files::reveal(&path) } else { files::open(&path) }
    };
    blocking(run).await??;
    Ok(Json(json!({})))
}

/// Scan one folder again without the rest of the drive.
async fn measure_folder(State(app): Shared, Json(p): Json<Place>) -> Reply {
    blocking(move || app.hub.disks.measure(&p.root, &p.at)).await??;
    Ok(Json(json!({})))
}

async fn scan_disk(State(app): Shared, Json(p): Json<Place>) -> Reply {
    blocking(move || app.hub.disks.start(&p.root)).await??;
    Ok(Json(json!({})))
}

async fn stop_scan(State(app): Shared) -> Reply {
    app.hub.disks.stop();
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct Daily {
    root: PathBuf,
    on: bool,
}

async fn measure_daily(State(app): Shared, Json(d): Json<Daily>) -> Reply {
    blocking(move || app.hub.disks.watch(&d.root, d.on)).await??;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct Surface {
    drive: String,
    #[serde(default)]
    quick: bool,
}

async fn check_surface(State(app): Shared, Json(s): Json<Surface>) -> Reply {
    // Someone on another device must not make a password window appear here.
    let ask = app.local_only;
    blocking(move || app.hub.disks.surface.start(&s.drive, s.quick, ask)).await??;
    Ok(Json(json!({})))
}

/// The partitions of all drives, and whether their file systems have errors on record.
async fn file_systems(State(app): Shared) -> Reply {
    Ok(Json(serde_json::to_value(blocking(move || app.hub.disks.book.file_systems()).await??)?))
}

/// Read all drives with the rights of the administrator.
async fn read_drives(State(app): Shared) -> Reply {
    let ask = app.local_only;
    Ok(Json(serde_json::to_value(
        blocking(move || app.hub.disks.book.read_all(ask).and_then(|()| app.hub.disks.book.file_systems())).await??,
    )?))
}

/// Why partitions cannot be changed through this address, if so.
fn no_parts(app: &App) -> Option<&'static str> {
    if !app.local_only {
        return Some("partitions are only changed from the PC itself");
    }
    (!app.hub.config.delete_files).then_some("deleting is switched off in the settings (delete_files)")
}
fn may_part(app: &App) -> Result<()> {
    no_parts(app).map_or(Ok(()), |why| anyhow::bail!(why))
}

async fn partitions(State(app): Shared) -> Reply {
    let why = no_parts(&app);
    let list = move || {
        let drives = crate::disks::drive::layouts().unwrap_or_default();
        let drives: Vec<_> =
            drives.iter().map(|d| json!({ "path": d.path, "model": d.model, "size": d.size, "stick": stick::is_stick(d.path.trim_start_matches("/dev/")) })).collect();
        let (makers, missing) = parts::makers();
        let changer = &app.hub.disks.changer;
        json!({ "drives": drives, "makers": makers, "missing": missing, "kinds": parts::KINDS, "may": why.is_none(),
            "why": why, "now": changer.state(), "found": *crate::hub::lock(&changer.found) })
    };
    Ok(Json(blocking(list).await?))
}

async fn partitions_now(State(app): Shared) -> Reply {
    let changer = &app.hub.disks.changer;
    Ok(Json(json!({ "now": changer.state(), "found": *crate::hub::lock(&changer.found) })))
}

#[derive(Deserialize)]
struct Planned {
    path: String,
    ops: Vec<parts::Op>,
}

async fn partitions_preview(State(app): Shared, Json(p): Json<Planned>) -> Reply {
    // A path in a request from elsewhere must not say which files are there.
    ensure_that(app.local_only || p.path.starts_with("/dev/"), "images are only opened from the PC itself")?;
    let view = move || {
        let mut v = parts::preview(&p.path, &p.ops)?;
        for x in v.after.parts.iter_mut().filter(|x| x.free.is_none() && x.mounts.is_empty()) {
            if let Some((free, time)) = x.uuid.as_ref().and_then(|u| app.hub.disks.book.free(u)) {
                (x.free, x.read) = (Some(free.min(x.size)), Some(time));
            }
        }
        anyhow::Ok(v)
    };
    Ok(Json(serde_json::to_value(blocking(view).await??)?))
}

async fn partitions_apply(State(app): Shared, Json(work): Json<parts::Work>) -> Reply {
    may_part(&app)?;
    blocking(move || app.hub.disks.changer.clone().start(work)).await??;
    Ok(Json(json!({})))
}

async fn partitions_stop(State(app): Shared) -> Reply {
    app.hub.disks.changer.stop();
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct OnDrive {
    path: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    part: u32,
    #[serde(default)]
    on: bool,
    name: Option<String>,
}

async fn partitions_search(State(app): Shared, Json(p): Json<OnDrive>) -> Reply {
    may_part(&app)?;
    blocking(move || app.hub.disks.changer.clone().start_search(p.path)).await??;
    Ok(Json(json!({})))
}

async fn partitions_image(State(app): Shared, Json(p): Json<OnDrive>) -> Reply {
    may_part(&app)?;
    blocking(move || parts::new_image(&p.path, p.size)).await??;
    Ok(Json(json!({})))
}

/// The system is only shown and changed on the PC itself: logs and settings tell too much.
fn own_pc(app: &App) -> Result<()> {
    ensure_that(app.local_only, "the system is only shown on the PC itself")
}

async fn system_view(State(app): Shared) -> Reply {
    let there = app.local_only && !control::stores().is_empty();
    let changes = if there { app.hub.control.changes() } else { Vec::new() };
    Ok(Json(json!({ "there": there, "windows": cfg!(windows), "stores": control::stores(), "changes": changes })))
}
async fn system_log(State(app): Shared, Query(q): Query<control::Query>) -> Reply {
    own_pc(&app)?;
    Ok(Json(serde_json::to_value(blocking(move || control::log(&q)).await??)?))
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Spot {
    own: bool,
    name: String,
    store: String,
    path: String,
}
async fn system_services(State(app): Shared, Query(q): Query<Spot>) -> Reply {
    own_pc(&app)?;
    Ok(Json(serde_json::to_value(blocking(move || control::services(q.own)).await??)?))
}
async fn system_service(State(app): Shared, Query(q): Query<Spot>) -> Reply {
    own_pc(&app)?;
    Ok(Json(serde_json::to_value(blocking(move || control::service(q.own, &q.name)).await??)?))
}
async fn system_tree(State(app): Shared, Query(q): Query<Spot>) -> Reply {
    own_pc(&app)?;
    Ok(Json(serde_json::to_value(blocking(move || control::tree(&q.store, &q.path)).await??)?))
}
async fn system_file(State(app): Shared, Query(q): Query<Spot>) -> Reply {
    own_pc(&app)?;
    Ok(Json(json!({ "text": blocking(move || control::file(&q.path)).await?? })))
}
async fn system_plan(State(app): Shared, Json(c): Json<control::Change>) -> Reply {
    own_pc(&app)?;
    Ok(Json(serde_json::to_value(blocking(move || app.hub.control.plan(&c)).await??)?))
}
async fn system_change(State(app): Shared, Json(c): Json<control::Change>) -> Reply {
    own_pc(&app)?;
    Ok(Json(serde_json::to_value(blocking(move || app.hub.control.apply(&c)).await??)?))
}
#[derive(Deserialize)]
struct Back {
    time: u64,
}
async fn system_undo(State(app): Shared, Json(b): Json<Back>) -> Reply {
    own_pc(&app)?;
    Ok(Json(serde_json::to_value(blocking(move || app.hub.control.undo(b.time)).await??)?))
}

/// How the PC starts.
async fn startup_view(State(app): Shared) -> Reply {
    let may = app.local_only;
    let mut v = blocking(move || app.hub.disks.starter.view()).await??;
    v["may"] = json!(may);
    Ok(Json(v))
}

#[derive(Deserialize)]
struct Fixes {
    fixes: Vec<startup::Fix>,
}

async fn startup_preview(State(app): Shared, Json(p): Json<Fixes>) -> Reply {
    Ok(Json(json!({ "steps": blocking(move || app.hub.disks.starter.steps(&p.fixes)).await?? })))
}

/// Repair, or with no repairs only look, as the administrator.
async fn startup_apply(State(app): Shared, Json(p): Json<Fixes>) -> Reply {
    ensure_that(app.local_only, "how the PC starts is only changed from the PC itself")?;
    blocking(move || app.hub.disks.starter.clone().start(p.fixes)).await??;
    Ok(Json(json!({})))
}

/// Folders and images of drives in a folder, to choose one.
async fn partitions_files(State(app): Shared, Query(p): Query<OnDrive>) -> Reply {
    may_part(&app)?;
    Ok(Json(serde_json::to_value(blocking(move || stick::browse(&p.path)).await??)?))
}

async fn partitions_inspect(State(app): Shared, Json(p): Json<OnDrive>) -> Reply {
    may_part(&app)?;
    Ok(Json(serde_json::to_value(blocking(move || stick::inspect(&p.path)).await??)?))
}

async fn partitions_mount(State(app): Shared, Json(p): Json<OnDrive>) -> Reply {
    may_part(&app)?;
    Ok(Json(json!({ "said": blocking(move || parts::mount(&p.path, p.part, p.on)).await?? })))
}

async fn partitions_saved(State(app): Shared, Query(p): Query<OnDrive>) -> Reply {
    let read = move || {
        let changer = &app.hub.disks.changer;
        anyhow::Ok(match p.name {
            Some(n) => json!({ "script": changer.script(&n)? }),
            None => json!({ "names": changer.saved(&p.path) }),
        })
    };
    Ok(Json(blocking(read).await??))
}

async fn stop_surface(State(app): Shared) -> Reply {
    app.hub.disks.surface.stop();
    Ok(Json(json!({})))
}

async fn snapshot(State(app): Shared) -> Reply {
    let mut v = serde_json::to_value(app.hub.snapshot())?;
    v["test"] = serde_json::to_value(app.runner.progress())?;
    v["version"] = json!(env!("CARGO_PKG_VERSION"));
    Ok(Json(v))
}

#[derive(Deserialize)]
struct Selection {
    #[serde(default)]
    ids: Vec<String>,
    seconds: u64,
}

async fn history(State(app): Shared, Json(q): Json<Selection>) -> Reply {
    let read = move || serde_json::to_value(app.hub.record_of(&q.ids, q.seconds, Some(1500)));
    Ok(Json(blocking(read).await??))
}

#[derive(Deserialize)]
struct At {
    time: u64,
}

/// The programs that were busy at some time; null if nothing was recorded.
async fn programs(State(app): Shared, Query(at): Query<At>) -> Reply {
    Ok(Json(serde_json::to_value(blocking(move || app.hub.programs(at.time)).await?)?))
}

#[derive(Deserialize)]
struct Used {
    of: Measure,
    seconds: u64,
}

/// Which programs used most of the processor, a card or the memory over time.
async fn program_usage(State(app): Shared, Query(q): Query<Used>) -> Reply {
    Ok(Json(serde_json::to_value(blocking(move || app.hub.usage(q.of, q.seconds)).await?)?))
}

fn may_end(app: &App) -> Result<()> {
    ensure!(app.hub.config.end_programs, "ending programs is switched off in the settings (end_programs)");
    Ok(())
}

/// End a process of the user. Only the dashboard asks for this, after a question.
async fn end_program(State(app): Shared, Json(e): Json<memory::End>) -> Reply {
    may_end(&app)?;
    Ok(Json(json!({ "ended": blocking(move || memory::end(e)).await?? })))
}

async fn memory_map(State(app): Shared) -> Reply {
    let read = move || {
        let mut v = serde_json::to_value(app.hub.memory())?;
        v["models"] = serde_json::to_value(app.hub.models(false))?;
        serde_json::Result::Ok(v)
    };
    Ok(Json(blocking(read).await??))
}

#[derive(Deserialize)]
struct Unload {
    url: String,
    #[serde(default)]
    name: Option<String>,
}

async fn unload(State(app): Shared, Json(u): Json<Unload>) -> Reply {
    may_end(&app)?;
    blocking(move || app.hub.unload(&u.url, u.name.as_deref())).await??;
    Ok(Json(json!({})))
}

async fn health(State(app): Shared) -> Reply {
    Ok(Json(serde_json::to_value(blocking(move || crate::health::check(&app.hub)).await?)?))
}

/// Ask the system's update service. Only on request, because it can take minutes.
async fn updates() -> Reply {
    Ok(Json(serde_json::to_value(blocking(crate::updates::check).await?)?))
}

/// Judge a frame time recording sent as the request body.
async fn frames(body: String) -> Reply {
    Ok(Json(serde_json::to_value(blocking(move || crate::frames::parse(&body)).await??)?))
}

async fn test_notifications(State(app): Shared) -> Reply {
    let results = blocking(move || app.hub.notifier().test()).await?;
    let results: Vec<Value> =
        results.into_iter().map(|(target, error)| json!({ "target": target, "error": error })).collect();
    Ok(Json(json!(results)))
}

fn download(table: Table, format: Format, name: &str) -> Result<Response, Error> {
    Ok(attachment(table.write(format)?, format, name))
}

fn attachment(bytes: Vec<u8>, format: Format, name: &str) -> Response {
    let file = format!("{name}-{}.{}", chrono::Local::now().format("%Y%m%d-%H%M%S"), format.extension());
    let headers = [
        (header::CONTENT_TYPE, format.mime().to_string()),
        (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{file}\"")),
    ];
    (headers, bytes).into_response()
}

#[derive(Deserialize)]
struct ExportHistory {
    ids: Vec<String>,
    seconds: u64,
    format: Format,
}

async fn export_history(State(app): Shared, Json(q): Json<ExportHistory>) -> Result<Response, Error> {
    blocking(move || download(export::history(&app.hub, &q.ids, q.seconds)?, q.format, "sensors")).await?
}

async fn info(State(app): Shared) -> Reply {
    blocking(move || app.bench.hardware(false)).await.map(Json)
}

/// Read the hardware again, for what was plugged in since.
async fn info_again(State(app): Shared) -> Reply {
    blocking(move || app.bench.hardware(true)).await.map(Json)
}

#[derive(Deserialize)]
struct Which {
    section: String,
    #[serde(default)]
    name: String,
}

/// All that is known of one device of the hardware list.
async fn device(State(app): Shared, Query(w): Query<Which>) -> Reply {
    let read = move || {
        let (list, drivers) = (app.bench.hardware(false), app.bench.scan(false));
        let mut d = crate::details::of(&list, &drivers.devices, &w.section, &w.name)?;
        if cfg!(target_os = "linux") && d.section == "Drives" {
            // An empty optical drive has none of this.
            d.drive = app.hub.disks.book.drive(&format!("/dev/{}", d.name)).ok();
        }
        anyhow::Ok(d)
    };
    Ok(Json(serde_json::to_value(blocking(read).await??)?))
}

async fn drivers(State(app): Shared) -> Reply {
    Ok(Json(serde_json::to_value(&*blocking(move || app.bench.scan(false)).await?)?))
}

async fn scan_drivers(State(app): Shared) -> Reply {
    Ok(Json(serde_json::to_value(&*blocking(move || app.bench.scan(true)).await?)?))
}

#[derive(Deserialize)]
struct Since {
    known: Option<u64>,
}

async fn chat(State(app): Shared, Query(since): Query<Since>) -> Json<Value> {
    Json(app.assistant.view(since.known))
}

async fn new_chat(State(app): Shared) -> Reply {
    app.assistant.clear();
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct Question {
    text: String,
}

async fn send(State(app): Shared, Json(q): Json<Question>) -> Reply {
    blocking(move || app.assistant.send(&q.text)).await??;
    Ok(Json(json!({})))
}

async fn stop_answer(State(app): Shared) -> Reply {
    app.assistant.stop();
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct Allow {
    step: usize,
    yes: bool,
}

async fn allow(State(app): Shared, Json(a): Json<Allow>) -> Reply {
    app.assistant.allow(a.step, a.yes)?;
    Ok(Json(json!({})))
}

async fn step(State(app): Shared, Path(at): Path<usize>) -> Reply {
    Ok(Json(app.assistant.result(at)?))
}

async fn ai_settings(State(app): Shared) -> Json<Value> {
    Json(app.assistant.settings())
}

async fn set_ai_settings(State(app): Shared, Json(c): Json<Change>) -> Reply {
    Ok(Json(blocking(move || app.assistant.change(c)).await??))
}

async fn model_servers() -> Reply {
    Ok(Json(json!(blocking(crate::ai::llm::find).await?)))
}

async fn models(State(app): Shared, Json(c): Json<Change>) -> Reply {
    Ok(Json(json!(blocking(move || app.assistant.models(c)).await??)))
}

async fn test_model(State(app): Shared) -> Reply {
    Ok(Json(blocking(move || app.assistant.test()).await??))
}

#[derive(Deserialize)]
struct ToolCall {
    name: String,
    #[serde(default)]
    arguments: Value,
}

/// For the MCP server that runs beside this one.
async fn tool(State(app): Shared, Json(t): Json<ToolCall>) -> Reply {
    Ok(Json(blocking(move || app.bench.call(&t.name, &t.arguments, &|| false)).await??))
}

/// MCP over HTTP: one message in, its answer out.
async fn mcp_message(State(app): Shared, Json(message): Json<Value>) -> Result<Response, Error> {
    let answer = blocking(move || mcp::handle(&message, false, |n, a| app.bench.call(n, a, &|| false))).await?;
    Ok(answer.map_or_else(|| StatusCode::ACCEPTED.into_response(), |a| Json(a).into_response()))
}

async fn alerts(State(app): Shared) -> Reply {
    let (rules, events) = app.hub.alert_rules();
    Ok(Json(json!({ "rules": rules, "events": events, "targets": app.hub.notifier().labels() })))
}

async fn set_alerts(State(app): Shared, Json(rules): Json<Vec<Rule>>) -> Reply {
    app.hub.set_alert_rules(rules)?;
    Ok(Json(json!({})))
}

async fn start_log(State(app): Shared) -> Reply {
    Ok(Json(json!({ "path": app.hub.start_log(None)? })))
}

async fn stop_log(State(app): Shared) -> Reply {
    Ok(Json(serde_json::to_value(app.hub.stop_log())?))
}

async fn reset(State(app): Shared) -> Reply {
    app.hub.reset_stats();
    Ok(Json(json!({})))
}

fn no_test(app: &App) -> Result<()> {
    ensure!(app.runner.progress().is_none(), "wait until the tests are done, or stop them");
    Ok(())
}

async fn project_view(State(app): Shared) -> Reply {
    Ok(Json(json!({ "open": app.hub.project(), "interval_ms": app.hub.interval_ms() })))
}

#[derive(Deserialize)]
struct Text {
    text: String,
}

/// What is in a project file, and what is different here.
async fn project_check(State(app): Shared, Json(t): Json<Text>) -> Reply {
    let look = move || {
        let p = Project::read(&t.text)?;
        let said = p.differences(&app.hub.current().1, &project::hardware(), Some(stress::gpus().len()));
        anyhow::Ok(json!({ "project": p, "differences": said }))
    };
    Ok(Json(blocking(look).await??))
}

async fn project_open(State(app): Shared, Json(t): Json<Text>) -> Reply {
    no_test(&app)?;
    let p = Project::read(&t.text)?;
    app.hub.open_project(p, true)?;
    project_view(State(app)).await
}

async fn project_close(State(app): Shared) -> Reply {
    no_test(&app)?;
    app.hub.close_project()?;
    Ok(Json(json!({})))
}

/// The page knows the graphs and the runs; the rest is known here.
#[derive(Deserialize)]
struct NewProject {
    name: String,
    notes: String,
    interval_ms: u64,
    /// Only these sensors in the log, or all that are here.
    log: Option<Vec<String>>,
    graphs: project::Graphs,
    pause: u64,
    runs: Vec<stress::Config>,
}

async fn project_export(State(app): Shared, Json(n): Json<NewProject>) -> Result<Response, Error> {
    let make = move || {
        let readings = app.hub.current().1;
        let available = readings.iter().find(|r| r.id == "memory/available").map_or(0, |r| r.value as u64);
        let mut p = Project {
            name: n.name,
            notes: n.notes,
            made: project::Made {
                program: env!("CARGO_PKG_VERSION").into(),
                date: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
                hardware: project::hardware(),
            },
            interval_ms: n.interval_ms,
            log: project::Log { sensors: n.log.unwrap_or_else(|| readings.iter().map(|r| r.id.clone()).collect()) },
            graphs: n.graphs,
            sensors: app.hub.tuning(),
            alerts: app.hub.alert_rules().0,
            tests: project::Tests { pause: n.pause, runs: n.runs },
            ..Project::default()
        };
        let mut seen = std::collections::HashSet::new();
        p.log.sensors.retain(|i| seen.insert(i.clone()));
        p.pin(available);
        p.validate()?;
        anyhow::Ok((p.write()?, p.file_name()))
    };
    let (text, name) = blocking(make).await??;
    // Only plain letters are safe in a header.
    let name: String = name.chars().map(|c| if c.is_ascii() { c } else { '_' }).collect();
    let headers = [
        (header::CONTENT_TYPE, "application/yaml; charset=utf-8".to_string()),
        (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}.yaml\"")),
    ];
    Ok((headers, text).into_response())
}

async fn project_measure(State(app): Shared) -> Reply {
    Ok(Json(json!({ "path": app.runner.measure()? })))
}

/// What can be tested here.
async fn tests(State(app): Shared) -> Reply {
    let own = app.hub.config.data_dir.clone();
    let gpus = tokio::task::spawn_blocking(stress::gpus);
    let drives = blocking(move || stress::storage::targets(&own)).await?;
    let gpus = gpus.await?;
    Ok(Json(json!({
        "gpus": gpus,
        "threads": std::thread::available_parallelism().map_or(1, |n| n.get()),
        "simd": stress::cpu::instruction_sets(),
        "cores": stress::cpu::cores(),
        "drives": drives,
    })))
}

#[derive(Deserialize)]
struct StartTests {
    runs: Vec<stress::Config>,
    #[serde(default)]
    pause: u64,
}

async fn start_tests(State(app): Shared, Json(q): Json<StartTests>) -> Reply {
    app.runner.start(q.runs, Duration::from_secs(q.pause.min(600)))?;
    Ok(Json(json!({})))
}

async fn stop_tests(State(app): Shared) -> Reply {
    app.runner.cancel();
    Ok(Json(json!({})))
}

async fn reports(State(app): Shared) -> Reply {
    let brief = move || app.runner.saved().into_iter().map(stress::Report::brief).collect::<Vec<_>>();
    Ok(Json(serde_json::to_value(blocking(brief).await?)?))
}

/// One report with its timeline.
async fn report(State(app): Shared, Path(id): Path<String>) -> Reply {
    Ok(Json(serde_json::to_value(blocking(move || app.runner.load(&id)).await??)?))
}

async fn plans(State(app): Shared) -> Reply {
    Ok(Json(serde_json::to_value(app.runner.plans()?)?))
}

async fn set_plans(State(app): Shared, Json(plans): Json<Vec<Plan>>) -> Reply {
    app.runner.save_plans(&plans)?;
    Ok(Json(json!({})))
}

async fn tuning(State(app): Shared) -> Reply {
    Ok(Json(serde_json::to_value(app.hub.tuning())?))
}

async fn set_tuning(State(app): Shared, Json(new): Json<Tuning>) -> Reply {
    app.hub.set_tuning(new)?;
    Ok(Json(json!({})))
}

/// The whole PC as one web page.
async fn system_report(State(app): Shared) -> Result<Response, Error> {
    blocking(move || {
        let drivers = app.bench.scan(false);
        let html = crate::report::system(&crate::inventory::collect(), &drivers, &app.hub.snapshot());
        Ok(attachment(html.into_bytes(), Format::Html, "system-report"))
    })
    .await?
}

#[derive(Deserialize)]
struct ExportReports {
    ids: Vec<String>,
    format: Format,
}

async fn export_reports(State(app): Shared, Json(q): Json<ExportReports>) -> Result<Response, Error> {
    blocking(move || {
        let mut chosen = app.runner.saved();
        chosen.retain(|r| q.ids.contains(&r.id));
        // The full reports say more than the table does.
        match q.format {
            Format::Json => Ok(attachment(serde_json::to_vec_pretty(&chosen)?, q.format, "benchmarks")),
            Format::Html => Ok(attachment(crate::report::runs(&chosen).into_bytes(), q.format, "benchmarks")),
            _ => download(export::comparison(&chosen), q.format, "benchmarks"),
        }
    })
    .await?
}

async fn delete_report(State(app): Shared, Path(id): Path<String>) -> Reply {
    app.runner.delete(&id)?;
    Ok(Json(json!({})))
}

/// Prometheus text format.
async fn metrics(State(app): Shared) -> Response {
    let escape = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', " ");
    let mut out = String::from(
        "# HELP system_monitor_sensor Current sensor value, in the unit given by the label.\n# TYPE system_monitor_sensor gauge\n",
    );
    for r in app.hub.current().1 {
        let kind = serde_json::to_value(r.kind).ok().and_then(|k| k.as_str().map(String::from)).unwrap_or_default();
        out.push_str(&format!(
            "system_monitor_sensor{{id=\"{}\",device=\"{}\",name=\"{}\",kind=\"{kind}\",unit=\"{}\"}} {}\n",
            escape(&r.id),
            escape(&r.device),
            escape(&r.name),
            r.kind.unit(),
            r.value
        ));
    }
    ([(header::CONTENT_TYPE, "text/plain; version=0.0.4")], out).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use tower::ServiceExt;

    fn app(address: &str, token: Option<&str>) -> Router {
        let hub = Hub::new(crate::config::Config {
            data_dir: std::env::temp_dir().join("system-monitor-none"),
            ..Default::default()
        });
        let options = Options { address: address.parse().unwrap(), port: 0, token: token.map(String::from) };
        options.validate().unwrap();
        router(hub.clone(), Runner::new(hub), options)
    }

    /// The dashboard also runs below a path of another server, so an address must not start at the root.
    #[test]
    fn the_dashboard_asks_with_relative_addresses() {
        let mut names = std::collections::HashMap::new();
        for (name, text) in [
            ("index.html", include_str!("../web/index.html")),
            ("app.js", include_str!("../web/app.js")),
            ("disks.js", include_str!("../web/disks.js")),
            ("hardware.js", include_str!("../web/hardware.js")),
            ("parts.js", include_str!("../web/parts.js")),
            ("stick.js", include_str!("../web/stick.js")),
            ("system.js", include_str!("../web/system.js")),
            ("project.js", include_str!("../web/project.js")),
            ("startup.js", include_str!("../web/startup.js")),
            ("ui.js", include_str!("../web/ui.js")),
            ("usage.js", include_str!("../web/usage.js")),
            ("memory.js", include_str!("../web/memory.js")),
            ("quick.js", include_str!("../web/quick.js")),
            ("assistant.js", include_str!("../web/assistant.js")),
            ("chart.js", include_str!("../web/chart.js")),
        ] {
            // The scripts share one page: a name that two of them declare stops the second from loading.
            for line in text.lines().filter(|_| name.ends_with(".js")) {
                let words = ["let ", "const ", "class ", "function ", "async function "];
                let Some(rest) = words.iter().find_map(|w| line.strip_prefix(w)) else { continue };
                let word = rest.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')).next().unwrap_or("");
                if let Some(other) = names.insert(word, name).filter(|_| !word.is_empty()) {
                    panic!("{name} and {other} both declare {word}");
                }
            }
            for start in ["\"/api", "'/api", "`/api", "src=\"/", "href=\"/"] {
                assert!(!text.contains(start), "{name} has an address that starts with {start}");
            }
        }
    }

    async fn status(app: Router, method: &str, path: &str, headers: &[(&str, &str)]) -> u16 {
        let mut r = Request::builder().method(method).uri(path);
        for (k, v) in headers {
            r = r.header(*k, *v);
        }
        app.oneshot(r.body(Body::empty()).unwrap()).await.unwrap().status().as_u16()
    }

    #[tokio::test]
    async fn other_sites_cannot_reach_a_local_monitor() {
        let app = app("127.0.0.1", None);
        let local = ("host", "localhost:8642");
        assert_eq!(status(app.clone(), "GET", "/api/snapshot", &[local]).await, 200);
        assert_eq!(status(app.clone(), "GET", "/api/snapshot", &[("host", "[::1]:8642")]).await, 200);
        assert_eq!(status(app.clone(), "GET", "/api/snapshot", &[("host", "evil.example")]).await, 403);
        assert_eq!(status(app.clone(), "GET", "/api/snapshot", &[("host", "localhost.evil.example")]).await, 403);
        assert_eq!(status(app.clone(), "POST", "/api/stats/reset", &[local]).await, 403);
        assert_eq!(status(app.clone(), "POST", "/api/programs/end", &[local]).await, 403);
        assert_eq!(status(app.clone(), "POST", "/api/memory/unload", &[local]).await, 403);
        assert_eq!(status(app.clone(), "DELETE", "/api/disks/file", &[local]).await, 403);
        assert_eq!(status(app.clone(), "POST", "/api/disks/file/open", &[local]).await, 403);
        assert_eq!(status(app, "POST", "/api/stats/reset", &[local, ("x-system-monitor", "1")]).await, 200);
    }

    #[tokio::test]
    async fn ending_programs_and_deleting_files_can_be_switched_off() {
        let hub = Hub::new(crate::config::Config {
            data_dir: std::env::temp_dir().join("system-monitor-none"),
            end_programs: false,
            delete_files: false,
            ..Default::default()
        });
        let options = Options { address: "127.0.0.1".parse().unwrap(), port: 0, token: None };
        let app = router(hub.clone(), Runner::new(hub), options);
        for (method, path, body) in [
            ("POST", "/api/programs/end", r#"{"pid":1,"started":1}"#),
            ("POST", "/api/memory/unload", r#"{"url":"http://127.0.0.1:1"}"#),
            ("DELETE", "/api/disks/file", r#"{"root":"/tmp","at":"x","mark":"","forever":true}"#),
        ] {
            let r =
                Request::builder().method(method).uri(path).header("host", "localhost").header("x-system-monitor", "1");
            let r = r.header("content-type", "application/json").body(Body::from(body)).unwrap();
            let r = app.clone().oneshot(r).await.unwrap();
            assert_eq!(r.status().as_u16(), 400);
            let text = axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap();
            assert!(String::from_utf8_lossy(&text).contains("switched off"));
        }
    }

    #[tokio::test]
    async fn speaks_mcp() {
        let ask = |body: &'static str| async move {
            let r = Request::post("/mcp").header("host", "localhost").header("x-system-monitor", "1");
            let r = r.header("content-type", "application/json").body(Body::from(body)).unwrap();
            let r = app("127.0.0.1", None).oneshot(r).await.unwrap();
            let status = r.status().as_u16();
            (status, String::from_utf8(axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap().to_vec()).unwrap())
        };
        let (status, tools) = ask(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).await;
        assert!(status == 200 && tools.contains("overview"));
        assert_eq!(ask(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).await, (202, String::new()));
        assert_eq!(status_of_get("/mcp").await, 405);
    }

    async fn status_of_get(path: &str) -> u16 {
        status(app("127.0.0.1", None), "GET", path, &[("host", "localhost")]).await
    }

    #[cfg(unix)]
    #[test]
    fn root_gets_a_token_that_only_root_can_read() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("system-monitor-token-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (token, path) = root_token(&dir).unwrap();
        let mode = || std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!((token.len(), mode()), (32, 0o600));
        assert_eq!(root_token(&dir).unwrap().0, token, "it stays the same after a restart");

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let next = root_token(&dir).unwrap().0;
        assert!(next != token && mode() == 0o600, "what others could read is replaced");

        // A link may lead to a file that somebody else controls.
        std::fs::rename(&path, dir.join("other")).unwrap();
        std::os::unix::fs::symlink(dir.join("other"), &path).unwrap();
        assert_ne!(root_token(&dir).unwrap().0, next);
        assert!(std::fs::symlink_metadata(&path).unwrap().is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn network_access_needs_the_token() {
        let exposed = |token: Option<&str>| Options {
            address: "0.0.0.0".parse().unwrap(),
            port: 0,
            token: token.map(String::from),
        };
        assert!(exposed(None).validate().is_err());
        assert!(exposed(Some("short")).validate().is_err());
        let app = app("0.0.0.0", Some("long-enough"));
        let host = ("host", "pc.lan");
        assert_eq!(status(app.clone(), "GET", "/", &[host]).await, 200);
        assert_eq!(status(app.clone(), "GET", "/metrics", &[host]).await, 401);
        assert_eq!(status(app.clone(), "GET", "/metrics", &[host, ("authorization", "Bearer long-enougH")]).await, 401);
        assert_eq!(status(app, "GET", "/metrics", &[host, ("authorization", "Bearer long-enough")]).await, 200);
    }
}
