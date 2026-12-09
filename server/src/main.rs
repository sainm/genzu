mod mcp;

use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Path, Query, Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use genzu::{
    Error, Evidence, Import, NewRun, ReadRequest, Repository, Run, Search, SearchRequest, Snapshot,
};
use genzu::{
    archive::MAX_ARCHIVE_BYTES,
    business_graph::{Graph, GraphQuery, GraphResult, SaveGraph},
    handoff::OutputKind,
    workflow::{Change, ReviewInput, Submit, Workflow},
};
use serde::Deserialize;
use serde_json::json;
use std::{env, io, net::Ipv4Addr, path::PathBuf};
use tokio::net::TcpListener;

#[derive(Clone)]
struct App {
    repo: Repository,
    web: PathBuf,
    authority: String,
}
struct ApiError(Error);
type Api<T> = Result<Json<T>, ApiError>;

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, msg) = match self.0 {
            Error::Invalid(msg) => (StatusCode::UNPROCESSABLE_ENTITY, "invalid_request", msg),
            Error::Missing => (
                StatusCode::NOT_FOUND,
                "not_found",
                "指定の対象が見つかりません",
            ),
            Error::Conflict => (
                StatusCode::CONFLICT,
                "conflict",
                "状態・版番号・識別子が一致しません。最新の状態を確認してください",
            ),
            Error::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "source_unavailable",
                "資料を読み出せません",
            ),
        };
        (status, Json(json!({"code":code,"message":msg}))).into_response()
    }
}

async fn work<T: Send + 'static>(f: impl FnOnce() -> genzu::Result<T> + Send + 'static) -> Api<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| ApiError(Error::Unavailable))?
        .map(Json)
        .map_err(ApiError)
}

async fn guard(State(app): State<App>, req: Request, next: Next) -> Response {
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|x| x.to_str().ok());
    let origin = req.headers().get(header::ORIGIN);
    let expected = format!("http://{}", app.authority);
    if host != Some(app.authority.as_str())
        || origin.is_some_and(|x| x.as_bytes() != expected.as_bytes())
        || req.uri().path().starts_with("/api/")
            && req.headers().get("x-genzu-local").is_none_or(|x| x != "1")
    {
        return (StatusCode::FORBIDDEN, Json(json!({"code":"local_access_only","message":"ローカルの Genzu からアクセスしてください"}))).into_response();
    }
    let mut result = next.run(req).await;
    for (k, v) in [
        ("cache-control", "no-store"),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
        (
            "content-security-policy",
            "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'",
        ),
    ] {
        result.headers_mut().insert(k, HeaderValue::from_static(v));
    }
    result
}

async fn imports(
    State(a): State<App>,
    Path(p): Path<String>,
    Json(x): Json<Import>,
) -> Api<Snapshot> {
    if x.files.iter().any(|f| f.archive_origin.is_some()) {
        return Err(ApiError(Error::Invalid(
            "ZIP の原本情報はサーバーが計算します",
        )));
    }
    work(move || a.repo.import(&p, x)).await
}
async fn list(State(a): State<App>, Path(p): Path<String>) -> Api<Vec<String>> {
    work(move || a.repo.snapshots(&p)).await
}
async fn snapshot(State(a): State<App>, Path((p, id)): Path<(String, String)>) -> Api<Snapshot> {
    work(move || a.repo.snapshot(&p, &id)).await
}
async fn evidence(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(x): Json<ReadRequest>,
) -> Api<Evidence> {
    work(move || a.repo.evidence(&p, &id, x)).await
}
async fn search(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(x): Json<SearchRequest>,
) -> Api<Search> {
    work(move || a.repo.search(&p, &id, x)).await
}
async fn create_run(
    State(a): State<App>,
    Path(p): Path<String>,
    Json(x): Json<NewRun>,
) -> Api<Run> {
    work(move || a.repo.create_run(&p, x)).await
}
async fn run(State(a): State<App>, Path((p, id)): Path<(String, String)>) -> Api<Run> {
    work(move || a.repo.run(&p, &id)).await
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ArchiveQuery {
    #[serde(default)]
    cp932: bool,
    base_snapshot_id: Option<String>,
}
async fn archive(
    State(a): State<App>,
    Path((p, group)): Path<(String, String)>,
    Query(q): Query<ArchiveQuery>,
    bytes: Bytes,
) -> Api<Snapshot> {
    work(move || {
        let added = genzu::archive::decode_zip(&group, &bytes, q.cp932)?;
        match q.base_snapshot_id {
            Some(id) => a.repo.extend_snapshot(&p, &id, &group, added),
            None => a.repo.import(&p, added),
        }
    })
    .await
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkflowQuery {
    revision: Option<u64>,
}
async fn workflow(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Query(q): Query<WorkflowQuery>,
) -> Api<Workflow> {
    work(move || match q.revision {
        Some(revision) => a.repo.workflow_at(&p, &id, revision),
        None => a.repo.workflow(&p, &id),
    })
    .await
}
async fn draft(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(x): Json<Submit>,
) -> Api<Workflow> {
    work(move || a.repo.submit(&p, &id, x, None)).await
}
async fn review(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(x): Json<ReviewInput>,
) -> Api<Workflow> {
    work(move || a.repo.review(&p, &id, x)).await
}
async fn cancel(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(x): Json<Change>,
) -> Api<Workflow> {
    work(move || a.repo.end_or_reopen(&p, &id, x, false)).await
}
async fn reopen(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(x): Json<Change>,
) -> Api<Workflow> {
    work(move || a.repo.end_or_reopen(&p, &id, x, true)).await
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportQuery {
    kind: OutputKind,
    revision: u64,
}
async fn export(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Query(q): Query<ExportQuery>,
) -> Result<Response, ApiError> {
    let is_handoff = matches!(q.kind, OutputKind::Handoff);
    let bytes = tokio::task::spawn_blocking(move || a.repo.delivery(&p, &id, q.revision, q.kind))
        .await
        .map_err(|_| ApiError(Error::Unavailable))?
        .map_err(ApiError)?;
    let name = if is_handoff {
        "genzu-handoff.zip"
    } else {
        "genzu-draft.zip"
    };
    Ok((
        [
            (header::CONTENT_TYPE, "application/zip"),
            (
                header::CONTENT_DISPOSITION,
                &format!("attachment; filename={name}"),
            ),
        ],
        Body::from(bytes),
    )
        .into_response())
}
async fn graph(State(a): State<App>, Path((p, id)): Path<(String, String)>) -> Api<Graph> {
    work(move || a.repo.graph(&p, &id)).await
}
async fn save_graph(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(x): Json<SaveGraph>,
) -> Api<Graph> {
    work(move || a.repo.save_graph(&p, &id, x)).await
}
async fn query_graph(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(x): Json<GraphQuery>,
) -> Api<GraphResult> {
    work(move || a.repo.query_graph(&p, &id, x)).await
}
async fn structure(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
) -> Api<genzu::structure::Structure> {
    work(move || a.repo.structure(&p, &id)).await
}
async fn static_file(dir: PathBuf, name: String, mime: &'static str) -> Response {
    tokio::task::spawn_blocking(move || match std::fs::read(dir.join(name)) {
        Ok(b) => ([(header::CONTENT_TYPE, mime)], Body::from(b)).into_response(),
        Err(_) => (
            StatusCode::NOT_FOUND,
            "Web files not built. Run npm ci && npm run build in web/.",
        )
            .into_response(),
    })
    .await
    .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}
async fn index(State(a): State<App>) -> Response {
    static_file(a.web, "index.html".into(), "text/html; charset=utf-8").await
}
async fn asset(State(a): State<App>, Path(n): Path<String>) -> Response {
    if !n
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        || n.starts_with('.')
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    let mime = if n.ends_with(".js") {
        "text/javascript; charset=utf-8"
    } else if n.ends_with(".css") {
        "text/css; charset=utf-8"
    } else {
        return StatusCode::NOT_FOUND.into_response();
    };
    static_file(a.web.join("assets"), n, mime).await
}

#[tokio::main]
async fn main() -> io::Result<()> {
    match env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [] => {}
        [mode] if mode == "mcp" => return mcp::serve().await,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Usage: genzu [mcp]",
            ));
        }
    }
    let port = env::var("GENZU_PORT")
        .ok()
        .map_or(Ok(4318), |s| s.parse::<u16>())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "GENZU_PORT must be a u16"))?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
    let authority = listener.local_addr()?.to_string();
    let app = App {
        repo: Repository::open(
            env::var_os("GENZU_DATA_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| ".genzu".into()),
        )
        .map_err(|_| io::Error::other("Cannot create data directory"))?,
        web: env::var_os("GENZU_WEB_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| "web/dist".into()),
        authority: authority.clone(),
    };
    let router = Router::new()
        .route("/", get(index))
        .route("/assets/{name}", get(asset))
        .route(
            "/api/v1/health",
            get(|| async { Json(json!({"status":"ok","stage":"non_ai_workbench"})) }),
        )
        .route(
            "/api/v1/projects/{project}/snapshots",
            get(list).post(imports),
        )
        .route("/api/v1/projects/{project}/snapshots/{id}", get(snapshot))
        .route(
            "/api/v1/projects/{project}/snapshots/{id}/read",
            post(evidence),
        )
        .route(
            "/api/v1/projects/{project}/snapshots/{id}/search",
            post(search),
        )
        .route("/api/v1/projects/{project}/runs", post(create_run))
        .route("/api/v1/projects/{project}/runs/{id}", get(run))
        .route(
            "/api/v1/projects/{project}/archive/{source_set}",
            post(archive).layer(DefaultBodyLimit::max(MAX_ARCHIVE_BYTES)),
        )
        .route(
            "/api/v1/projects/{project}/runs/{id}/workflow",
            get(workflow),
        )
        .route("/api/v1/projects/{project}/runs/{id}/draft", post(draft))
        .route("/api/v1/projects/{project}/runs/{id}/review", post(review))
        .route("/api/v1/projects/{project}/runs/{id}/cancel", post(cancel))
        .route("/api/v1/projects/{project}/runs/{id}/reopen", post(reopen))
        .route("/api/v1/projects/{project}/runs/{id}/export", get(export))
        .route(
            "/api/v1/projects/{project}/runs/{id}/graph",
            get(graph).post(save_graph),
        )
        .route(
            "/api/v1/projects/{project}/runs/{id}/graph/query",
            post(query_graph),
        )
        .route(
            "/api/v1/projects/{project}/runs/{id}/structure",
            get(structure),
        )
        .layer(DefaultBodyLimit::max(36 * 1024 * 1024))
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app);
    println!("Genzu: http://{authority}");
    axum::serve(listener, router)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
}
