mod mcp;

use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Path, Query, Request, State},
    handler::Handler,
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
    generation::{GenerationView, StartGeneration},
    handoff::OutputKind,
    restoration::{
        AddSnapshot, Case, CaseView, FrozenPlan, IssuedDelivery, NewCase, StudioSelection,
    },
    workflow::{Change, ReviewInput, Submit, Workflow},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{env, io, net::Ipv4Addr, path::PathBuf};
use tokio::net::TcpListener;

#[derive(Clone)]
struct App {
    repo: Repository,
    web: PathBuf,
    authority: String,
    studio_only: bool,
    agent_setup: Option<serde_json::Value>,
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
            "default-src 'none'; img-src 'self' data:; script-src 'self'; style-src 'self'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'",
        ),
    ] {
        result.headers_mut().insert(k, HeaderValue::from_static(v));
    }
    result
}

async fn local_agent_setup(State(a): State<App>) -> Api<serde_json::Value> {
    // Only advertised through the existing loopback/origin/custom-header guard.
    // This describes the currently running binary; the Web server launches nothing.
    a.agent_setup.map(Json).ok_or(ApiError(Error::Unavailable))
}

async fn imports(
    State(a): State<App>,
    Path(p): Path<String>,
    Json(x): Json<Import>,
) -> Api<Snapshot> {
    if x.vcs_origins.iter().any(|v| v.resolved_from.is_some()) {
        return Err(ApiError(Error::Invalid(
            "取得元の確認はリポジトリ取込で行います",
        )));
    }
    if x.files.iter().any(|f| f.archive_origin.is_some()) {
        return Err(ApiError(Error::Invalid(
            "ZIP の原本情報はサーバーが計算します",
        )));
    }
    work(move || a.repo.import(&p, x)).await
}
async fn fetch_vcs(
    State(a): State<App>,
    Path(p): Path<String>,
    Json(input): Json<genzu::vcs::Fetch>,
) -> Api<Snapshot> {
    work(move || genzu::vcs::import(&a.repo, &p, input)).await
}
async fn list(State(a): State<App>, Path(p): Path<String>) -> Api<Vec<String>> {
    work(move || a.repo.snapshots(&p)).await
}
async fn snapshot(State(a): State<App>, Path((p, id)): Path<(String, String)>) -> Api<Snapshot> {
    work(move || a.repo.snapshot(&p, &id)).await
}
// Whole-Snapshot endpoints remain available to the import workbench.
// Investigations always resolve the fixed source groups on the server.
async fn run_sources(State(a): State<App>, Path((p, id)): Path<(String, String)>) -> Api<Snapshot> {
    work(move || a.repo.run_snapshot(&p, &id)).await
}
async fn run_evidence(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(x): Json<ReadRequest>,
) -> Api<Evidence> {
    work(move || a.repo.run_evidence(&p, &id, x)).await
}
async fn run_search(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(x): Json<SearchRequest>,
) -> Api<Search> {
    work(move || a.repo.run_search(&p, &id, x)).await
}
async fn run_indexed_search(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(req): Json<genzu::search_index::IndexedSearchRequest>,
) -> Api<genzu::search_index::IndexedSearchPage> {
    work(move || a.repo.run_indexed_search(&p, &id, req)).await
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
async fn indexed_search(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(req): Json<genzu::search_index::IndexedSearchRequest>,
) -> Api<genzu::search_index::IndexedSearchPage> {
    work(move || a.repo.indexed_search(&p, &id, req)).await
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RunRequest {
    snapshot_id: String,
    target: String,
    idempotency_key: String,
    studio: Option<StudioSelection>,
}
async fn create_run(
    State(a): State<App>,
    Path(p): Path<String>,
    Json(x): Json<RunRequest>,
) -> Api<Run> {
    let input = NewRun {
        snapshot_id: x.snapshot_id,
        target: x.target,
        idempotency_key: x.idempotency_key,
    };
    work(move || match x.studio {
        Some(selection) => a.repo.create_studio_run(&p, input, selection),
        None => a.repo.create_run(&p, input),
    })
    .await
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProfileSelection {
    source_set_ids: Vec<String>,
}

async fn selected_project_profile(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(selection): Json<ProfileSelection>,
) -> Api<Value> {
    profile_response(a, p, id, selection.source_set_ids).await
}

async fn project_profile(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
) -> Api<Value> {
    profile_response(a, p, id, vec![]).await
}

async fn profile_response(a: App, p: String, id: String, selected: Vec<String>) -> Api<Value> {
    work(move || {
        let groups = if selected.is_empty() {
            let snap = a.repo.snapshot(&p, &id)?;
            snap.files
                .iter()
                .map(|f| f.source_set_id.clone())
                .chain(
                    snap.excluded
                        .iter()
                        .flatten()
                        .map(|f| f.source_set_id.clone()),
                )
                .collect::<std::collections::BTreeSet<_>>()
        } else {
            selected.iter().cloned().collect()
        };
        let mut value =
            serde_json::to_value(a.repo.project_profile_for_groups(&p, &id, &selected)?)
                .map_err(|_| Error::Unavailable)?;
        let groups = groups.into_iter().collect::<Vec<_>>();
        let revision = genzu::restoration::plan_hash(&id, &groups, &value["plan"])?;
        value["bookPlanRevision"] = json!(revision);
        value["sourceSetIds"] = json!(groups);
        Ok(value)
    })
    .await
}
async fn create_case(
    State(a): State<App>,
    Path(p): Path<String>,
    Json(x): Json<NewCase>,
) -> Api<Case> {
    work(move || a.repo.create_case(&p, x)).await
}
async fn list_cases(State(a): State<App>, Path(p): Path<String>) -> Api<Vec<Case>> {
    work(move || a.repo.list_cases(&p)).await
}
async fn case_view(State(a): State<App>, Path((p, id)): Path<(String, String)>) -> Api<CaseView> {
    work(move || a.repo.case_view(&p, &id)).await
}
async fn case_snapshot(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(x): Json<AddSnapshot>,
) -> Api<CaseView> {
    work(move || a.repo.add_case_snapshot(&p, &id, &x.snapshot_id)).await
}
async fn book_plan(State(a): State<App>, Path((p, id)): Path<(String, String)>) -> Api<FrozenPlan> {
    work(move || a.repo.frozen_plan(&p, &id)?.ok_or(Error::Missing)).await
}
async fn attest(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(input): Json<genzu::discovery::Check>,
) -> Api<genzu::coverage::Coverage> {
    work(move || a.repo.attest_discovery(&p, &id, input)).await
}
async fn coverage(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
) -> Api<genzu::coverage::Coverage> {
    work(move || {
        let mut result = a.repo.coverage(&p, &id)?;
        if a.studio_only && a.repo.run(&p, &id)?.case_id.is_none() {
            result.studio_required = true;
            result.formal_allowed = false;
            result.reasons.push(
                "運用設定により旧 Run は草案のみです。固定版から設計書一式を開始してください"
                    .into(),
            );
        }
        Ok(result)
    })
    .await
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LimitedDelivery {
    revision: u64,
    use_case_ids: Vec<String>,
}
async fn limited_delivery(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(x): Json<LimitedDelivery>,
) -> std::result::Result<Response, ApiError> {
    let (bytes, receipt) = tokio::task::spawn_blocking(move || {
        let bytes = a
            .repo
            .limited_delivery(&p, &id, x.revision, x.use_case_ids)?;
        let receipt = a
            .repo
            .retain_delivery(&p, &id, x.revision, "limited", &bytes)?;
        Ok::<_, Error>((bytes, receipt))
    })
    .await
    .map_err(|_| ApiError(Error::Unavailable))?
    .map_err(ApiError)?;
    Ok(issued_zip(bytes, "genzu-limited-handoff.zip", receipt))
}
async fn issued_deliveries(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
) -> Api<Vec<IssuedDelivery>> {
    work(move || a.repo.issued_deliveries(&p, &id)).await
}
async fn download_issued(
    State(a): State<App>,
    Path((p, id, delivery)): Path<(String, String, String)>,
) -> std::result::Result<Response, ApiError> {
    let (receipt, bytes) =
        tokio::task::spawn_blocking(move || a.repo.download_issued(&p, &id, &delivery))
            .await
            .map_err(|_| ApiError(Error::Unavailable))?
            .map_err(ApiError)?;
    let name = if receipt.mode == "limited" {
        "genzu-limited-handoff.zip"
    } else {
        "genzu-handoff.zip"
    };
    Ok(issued_zip(bytes, name, Some(receipt)))
}
fn issued_zip(bytes: Vec<u8>, name: &str, receipt: Option<IssuedDelivery>) -> Response {
    let issued_name = receipt.as_ref().map(|r| {
        format!(
            "genzu-{}-{}-r{}-{}.zip",
            r.mode,
            &r.run_id[..12],
            r.revision,
            &r.delivery_id[..12]
        )
    });
    let mut response = zip_response(bytes, issued_name.as_deref().unwrap_or(name));
    if let Some(id) = receipt.and_then(|r| HeaderValue::from_str(&r.delivery_id).ok()) {
        response.headers_mut().insert("x-genzu-delivery-id", id);
    }
    response
}
async fn run(State(a): State<App>, Path((p, id)): Path<(String, String)>) -> Api<Run> {
    work(move || a.repo.run(&p, &id)).await
}
async fn generation(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
) -> Api<GenerationView> {
    work(move || a.repo.generation(&p, &id)).await
}
async fn start_generation(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(input): Json<StartGeneration>,
) -> Api<GenerationView> {
    work(move || a.repo.start_generation(&p, &id, input)).await
}
async fn assemble_generation(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
) -> Api<Workflow> {
    work(move || a.repo.assemble_generation(&p, &id)).await
}
async fn recover_generation(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(input): Json<genzu::generation::RecoverUnits>,
) -> Api<GenerationView> {
    work(move || a.repo.recover_generation(&p, &id, input)).await
}
async fn resolve_sources(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(input): Json<genzu::generation::ResolveSources>,
) -> Api<GenerationView> {
    work(move || a.repo.resolve_generation_sources(&p, &id, input)).await
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RetryEpoch {
    #[serde(default)]
    expected_revision: u64,
}
async fn retry_generation(
    State(a): State<App>,
    Path((p, id, unit)): Path<(String, String, String)>,
    Query(epoch): Query<RetryEpoch>,
) -> Api<GenerationView> {
    work(move || {
        a.repo
            .retry_generation_unit_at(&p, &id, &unit, epoch.expected_revision)
    })
    .await
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ArchiveQuery {
    #[serde(default)]
    cp932: bool,
    base_snapshot_id: Option<String>,
    vcs_system: Option<genzu::VcsSystem>,
    vcs_revision: Option<String>,
}
async fn archive(
    State(a): State<App>,
    Path((p, group)): Path<(String, String)>,
    Query(q): Query<ArchiveQuery>,
    bytes: Bytes,
) -> Api<Snapshot> {
    work(move || {
        let origin = match (q.vcs_system, q.vcs_revision) {
            (None, None) => None,
            (Some(system), Some(revision)) => Some(genzu::VcsOrigin {
                resolved_from: None,
                source_set_id: group.clone(),
                system,
                revision,
            }),
            _ => return Err(Error::Invalid("バージョン管理の種類と版を指定してください")),
        };
        let mut added = genzu::archive::decode_zip(&group, &bytes, q.cp932)?;
        added.vcs_origins.extend(origin);
        match q.base_snapshot_id {
            Some(id) => a.repo.extend_snapshot(&p, &id, &group, added),
            None => a.repo.import(&p, added),
        }
    })
    .await
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DocumentInput {
    name: String,
    base_snapshot_id: Option<String>,
}
async fn add_document(
    State(a): State<App>,
    Path((p, group)): Path<(String, String)>,
    Query(q): Query<DocumentInput>,
    bytes: Bytes,
) -> Api<Snapshot> {
    work(move || {
        if q.name.contains('/') {
            return Err(Error::Invalid("資料名はファイル名だけ指定してください"));
        }
        let file = genzu::document_extract::extract_for_import(&group, &q.name, &bytes)?;
        let input = Import {
            files: vec![file],
            excluded: Some(Vec::new()),
            vcs_origins: Vec::new(),
        };
        match q.base_snapshot_id {
            Some(id) => a.repo.extend_snapshot(&p, &id, &group, input),
            None => a.repo.import(&p, input),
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
    headers: axum::http::HeaderMap,
) -> Result<Response, ApiError> {
    let record = work(move || match q.revision {
        Some(revision) => a.repo.workflow_at(&p, &id, revision),
        None => a.repo.workflow(&p, &id),
    })
    .await?;
    let tag = format!(r#""{}-{}""#, record.run_id, record.revision);
    let mut res = if headers
        .get(header::IF_NONE_MATCH)
        .is_some_and(|v| v.as_bytes() == tag.as_bytes())
    {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        record.into_response()
    };
    res.headers_mut().insert(
        header::ETAG,
        HeaderValue::from_str(&tag).map_err(|_| ApiError(Error::Unavailable))?,
    );
    Ok(res)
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
async fn review_increment(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(x): Json<ReviewInput>,
) -> Api<Workflow> {
    work(move || a.repo.review_increment(&p, &id, x)).await
}
async fn cancel(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(x): Json<Change>,
) -> Api<Workflow> {
    work(move || a.repo.end_or_reopen(&p, &id, x, false)).await
}
async fn request_missing_use_case(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(x): Json<genzu::workflow::MissingUseCase>,
) -> Api<Workflow> {
    work(move || a.repo.request_missing_use_case(&p, &id, x)).await
}
async fn reopen(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(x): Json<Change>,
) -> Api<Workflow> {
    work(move || a.repo.end_or_reopen(&p, &id, x, true)).await
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExportQuery {
    kind: OutputKind,
    revision: u64,
    graph_revision: Option<u64>,
}
async fn export(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Query(q): Query<ExportQuery>,
) -> Result<Response, ApiError> {
    let is_handoff = matches!(q.kind, OutputKind::Handoff);
    let (bytes, receipt) = tokio::task::spawn_blocking(move || {
        if is_handoff && a.studio_only && a.repo.run(&p, &id)?.case_id.is_none() {
            return Err(Error::Invalid(
                "この環境では復元案件に属する Run のみ正式交付できます",
            ));
        }
        let bytes = a
            .repo
            .delivery(&p, &id, q.revision, q.kind, q.graph_revision)?;
        let receipt = if is_handoff {
            a.repo
                .retain_delivery(&p, &id, q.revision, "formal", &bytes)?
        } else {
            None
        };
        Ok::<_, Error>((bytes, receipt))
    })
    .await
    .map_err(|_| ApiError(Error::Unavailable))?
    .map_err(ApiError)?;
    let name = if is_handoff {
        "genzu-handoff.zip"
    } else {
        "genzu-draft.zip"
    };
    Ok(issued_zip(bytes, name, receipt))
}
fn zip_response(bytes: Vec<u8>, name: &str) -> Response {
    (
        [
            (header::CONTENT_TYPE, "application/zip"),
            (
                header::CONTENT_DISPOSITION,
                &format!("attachment; filename={name}"),
            ),
        ],
        Body::from(bytes),
    )
        .into_response()
}
async fn graph(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Query(q): Query<WorkflowQuery>,
) -> Api<Graph> {
    work(move || match q.revision {
        Some(rev) => a.repo.graph_at(&p, &id, rev),
        None => a.repo.graph(&p, &id),
    })
    .await
}
async fn graph_import(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(input): Json<genzu::business_graph::ImportStructureCandidate>,
) -> Api<Graph> {
    work(move || a.repo.import_structure_candidate(&p, &id, input)).await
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
async fn evaluations(State(a): State<App>, Path((p, id)): Path<(String, String)>) -> Api<Value> {
    work(move || a.repo.evaluations(&p, &id)).await
}
async fn evaluate(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(input): Json<genzu::evaluation::Request>,
) -> Api<Value> {
    work(move || a.repo.evaluate(&p, &id, input)).await
}
async fn increment(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Json(input): Json<genzu::generation::Increment>,
) -> Api<GenerationView> {
    work(move || a.repo.apply_increment(&p, &id, input)).await
}
async fn investigation(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Query(q): Query<genzu::investigation::Query>,
) -> Api<Value> {
    work(move || a.repo.investigation(&p, &id, q)).await
}
async fn structure(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Query(q): Query<genzu::structure::StructureQuery>,
) -> Api<genzu::structure::Structure> {
    work(move || a.repo.structure_page(&p, &id, q)).await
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
    let data_dir = std::path::absolute(
        env::var_os("GENZU_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| ".genzu".into()),
    )?;
    let app = App {
        repo: Repository::open(data_dir.clone())
            .map_err(|_| io::Error::other("Cannot create data directory"))?,
        agent_setup: env::current_exe().ok().zip(data_dir.to_str()).and_then(|(command, data)| {
            Some(json!({"command":command.to_str()?, "args":["mcp"], "env":{"GENZU_DATA_DIR":data}}))
        }),
        web: env::var_os("GENZU_WEB_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| "web/dist".into()),
        authority: authority.clone(),
        studio_only: match env::var_os("GENZU_REQUIRE_STUDIO").as_deref(){
          None=>false,Some(v) if v=="1"=>true,Some(v) if v=="0"=>false,
          _=>return Err(io::Error::new(io::ErrorKind::InvalidInput,"GENZU_REQUIRE_STUDIO must be 1 or 0")),
        },
    };
    let router = Router::new()
        .route("/", get(index))
        .route("/assets/{name}", get(asset))
        .route("/api/v1/local-agent/setup", get(local_agent_setup))
        .route(
            "/api/v1/projects/{project}/vcs-import",
            post(fetch_vcs).layer(DefaultBodyLimit::max(8192)),
        )
        .route(
            "/api/v1/health",
            get(|| async { Json(json!({"status":"ok","stage":"non_ai_workbench"})) }),
        )
        .route(
            "/api/v1/projects/{project}/snapshots",
            get(list).post(imports.layer(DefaultBodyLimit::max(144 * 1024 * 1024))),
        )
        .route("/api/v1/projects/{project}/snapshots/{id}", get(snapshot))
        .route(
            "/api/v1/projects/{project}/snapshots/{id}/project-profile",
            get(project_profile).post(selected_project_profile),
        )
        .route(
            "/api/v1/projects/{project}/cases",
            get(list_cases).post(create_case),
        )
        .route("/api/v1/projects/{project}/cases/{id}", get(case_view))
        .route(
            "/api/v1/projects/{project}/cases/{id}/snapshots",
            post(case_snapshot),
        )
        .route(
            "/api/v1/projects/{project}/snapshots/{id}/read",
            post(evidence),
        )
        .route(
            "/api/v1/projects/{project}/snapshots/{id}/search",
            post(search),
        )
        .route(
            "/api/v1/projects/{project}/snapshots/{id}/indexed-search",
            post(indexed_search),
        )
        .route(
            "/api/v1/projects/{project}/document/{source_set}",
            post(add_document).layer(DefaultBodyLimit::max(genzu::MAX_FILE_BYTES)),
        )
        .route(
            "/api/v1/templates",
            get(|| async { Json(genzu::handoff::template_schema()) }),
        )
        .route("/api/v1/projects/{project}/runs", post(create_run))
        .route(
            "/api/v1/projects/{project}/runs/{id}/evaluations",
            get(evaluations)
                .post(evaluate)
                .layer(DefaultBodyLimit::max(256 * 1024)),
        )
        .route(
            "/api/v1/projects/{project}/runs/{id}/generation/increment",
            post(increment),
        )
        .route(
            "/api/v1/projects/{project}/runs/{id}/investigation",
            get(investigation),
        )
        .route("/api/v1/projects/{project}/runs/{id}", get(run))
        .route(
            "/api/v1/projects/{project}/runs/{id}/sources",
            get(run_sources),
        )
        .route(
            "/api/v1/projects/{project}/runs/{id}/read",
            post(run_evidence),
        )
        .route(
            "/api/v1/projects/{project}/runs/{id}/search",
            post(run_search),
        )
        .route(
            "/api/v1/projects/{project}/runs/{id}/indexed-search",
            post(run_indexed_search),
        )
        .route(
            "/api/v1/projects/{project}/runs/{id}/book-plan",
            get(book_plan),
        )
        .route(
            "/api/v1/projects/{project}/runs/{id}/coverage",
            get(coverage).post(attest),
        )
        .route(
            "/api/v1/projects/{project}/runs/{id}/deliveries/limited",
            post(limited_delivery),
        )
        .route(
            "/api/v1/projects/{project}/runs/{id}/deliveries",
            get(issued_deliveries),
        )
        .route(
            "/api/v1/projects/{project}/runs/{id}/deliveries/{delivery}/download",
            get(download_issued),
        )
        .route(
            "/api/v1/projects/{project}/archive/{source_set}",
            post(archive).layer(DefaultBodyLimit::max(MAX_ARCHIVE_BYTES)),
        )
        .route(
            "/api/v1/projects/{project}/runs/{id}/workflow",
            get(workflow),
        )
        .route(
            "/api/v1/projects/{project}/runs/{id}/generation",
            get(generation).post(start_generation),
        )
        .route(
            "/api/v1/projects/{project}/runs/{id}/generation/assemble",
            post(assemble_generation),
        )
        .route(
            "/api/v1/projects/{project}/runs/{id}/generation/recover",
            post(recover_generation),
        )
        .route(
            "/api/v1/projects/{project}/runs/{id}/generation/source-decisions",
            post(resolve_sources),
        )
        .route(
            "/api/v1/projects/{project}/runs/{id}/generation/units/{unit}/retry",
            post(retry_generation),
        )
        .route("/api/v1/projects/{project}/runs/{id}/draft", post(draft))
        .route("/api/v1/projects/{project}/runs/{id}/review", post(review))
        .route(
            "/api/v1/projects/{project}/runs/{id}/review-decisions",
            post(review_increment),
        )
        .route("/api/v1/projects/{project}/runs/{id}/cancel", post(cancel))
        .route("/api/v1/projects/{project}/runs/{id}/reopen", post(reopen))
        .route(
            "/api/v1/projects/{project}/runs/{id}/missing-use-case",
            post(request_missing_use_case),
        )
        .route("/api/v1/projects/{project}/runs/{id}/export", get(export))
        .route(
            "/api/v1/projects/{project}/runs/{id}/graph",
            get(graph).post(save_graph),
        )
        .route(
            "/api/v1/projects/{project}/runs/{id}/graph/import",
            post(graph_import),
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
