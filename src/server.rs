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
use crate::disks::surface;
use crate::export::{self, Format, Table};
use crate::hub::Hub;
use crate::memory;
use crate::network::View;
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
        .route("/api/disks/scan", post(scan_disk).delete(stop_scan))
        .route("/api/disks/daily", post(measure_daily))
        .route("/api/disks/surface", post(check_surface).delete(stop_surface))
        .route("/api/updates", post(updates))
        .route("/api/frames", post(frames).layer(DefaultBodyLimit::max(200 << 20)))
        .route("/api/notify/test", post(test_notifications))
        .route("/api/info", get(info))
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
    Ok(Json(blocking(move || app.hub.disks.state(app.hub.archive())).await?))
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
    blocking(move || app.bench.hardware()).await.map(Json)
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
        for (name, text) in [
            ("index.html", include_str!("../web/index.html")),
            ("app.js", include_str!("../web/app.js")),
            ("disks.js", include_str!("../web/disks.js")),
            ("ui.js", include_str!("../web/ui.js")),
            ("usage.js", include_str!("../web/usage.js")),
            ("memory.js", include_str!("../web/memory.js")),
            ("quick.js", include_str!("../web/quick.js")),
            ("assistant.js", include_str!("../web/assistant.js")),
            ("chart.js", include_str!("../web/chart.js")),
        ] {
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
        assert_eq!(status(app, "POST", "/api/stats/reset", &[local, ("x-system-monitor", "1")]).await, 200);
    }

    #[tokio::test]
    async fn ending_programs_can_be_switched_off() {
        let hub = Hub::new(crate::config::Config {
            data_dir: std::env::temp_dir().join("system-monitor-none"),
            end_programs: false,
            ..Default::default()
        });
        let options = Options { address: "127.0.0.1".parse().unwrap(), port: 0, token: None };
        let app = router(hub.clone(), Runner::new(hub), options);
        for (path, body) in [
            ("/api/programs/end", r#"{"pid":1,"started":1}"#),
            ("/api/memory/unload", r#"{"url":"http://127.0.0.1:1"}"#),
        ] {
            let r = Request::post(path).header("host", "localhost").header("x-system-monitor", "1");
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
