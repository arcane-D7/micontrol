//! Public, model-scoped Xiaomi driver catalog and observational CDN manifest.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    future::Future,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use url::Url;

use crate::hw::errors::{HardwareError, HardwareResult};

fn catalog_err(message: impl Into<String>) -> HardwareError {
    HardwareError::Other(message.into())
}

const PAGE_LIMIT: usize = 2 * 1024 * 1024;
const PORTAL: &str = "https://www.mi.com/service/notebook/drivers/";
const CDN_HOST: &str = "cdn.cnbj1.fds.api.mi-img.com";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriverCatalogState {
    Empty,
    Fetching,
    Ready,
    Stale,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DriverCatalogItem {
    pub id: String,
    pub title: String,
    pub url: String,
    pub version: Option<String>,
    pub size: Option<u64>,
    pub etag: Option<String>,
    pub content_length: Option<u64>,
    pub content_md5: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    pub last_modified: Option<String>,
    /// `confirmed` only when this HEAD matches a previous complete manifest.
    pub manifest_state: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DriverCatalogRefreshResult {
    pub status: String,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriverCatalog {
    pub model: Option<String>,
    pub state: DriverCatalogState,
    pub items: Vec<DriverCatalogItem>,
    pub source: Option<String>,
    pub fetched_at: Option<u64>,
    pub reason: Option<String>,
    #[serde(default)]
    pub last_refresh_attempt: Option<u64>,
    #[serde(default)]
    pub last_refresh_result: Option<DriverCatalogRefreshResult>,
}

impl DriverCatalog {
    fn failed(model: Option<String>, reason: impl Into<String>) -> Self {
        Self {
            model,
            state: DriverCatalogState::Failed,
            items: Vec::new(),
            source: None,
            fetched_at: None,
            reason: Some(reason.into()),
            last_refresh_attempt: None,
            last_refresh_result: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Manifest {
    etag: Option<String>,
    content_length: Option<u64>,
    content_md5: Option<String>,
    last_modified: Option<String>,
}

#[derive(Debug, Clone)]
struct CatalogEntry {
    id: String,
    title: String,
    url: String,
    version: Option<String>,
    size: Option<u64>,
    sha256: Option<String>,
}

pub fn valid_model_slug(slug: &str) -> bool {
    (3..=32).contains(&slug.len())
        && slug
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
}

fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn percent_encode_url(raw: &str) -> HardwareResult<String> {
    let trimmed = raw.trim();
    let url = Url::parse(trimmed).map_err(|e| catalog_err(format!("URL inválido: {e}")))?;
    if url.scheme() != "https" || url.host_str() != Some(CDN_HOST) {
        return Err(catalog_err("URL fora da CDN oficial permitida"));
    }
    Ok(url.to_string())
}

/// Extract the PageData object using balanced braces, ignoring braces in JS strings.
fn page_data_slice(html: &str) -> HardwareResult<&str> {
    let marker = "PageData";
    let start = html
        .find(marker)
        .ok_or_else(|| catalog_err("PageData ausente"))?
        + marker.len();
    let rest = &html[start..];
    let open_rel = rest
        .find('{')
        .ok_or_else(|| catalog_err("PageData sem objecto"))?;
    let open = start + open_rel;
    let bytes = html.as_bytes();
    let (mut depth, mut quoted, mut escaped) = (0i32, false, false);
    for i in open..bytes.len() {
        let c = bytes[i];
        if quoted {
            if escaped {
                escaped = false;
            } else if c == b'\\' {
                escaped = true;
            } else if c == b'"' {
                quoted = false;
            }
            continue;
        }
        match c {
            b'"' => quoted = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Ok(&html[open..=i]);
                }
            }
            _ => {}
        }
    }
    Err(catalog_err("PageData incompleto"))
}

fn size_from_description(value: &Value) -> Option<u64> {
    let text = value.as_str()?.trim();
    let mut parts = text.split_whitespace();
    let amount: f64 = parts.next()?.parse().ok()?;
    let unit = parts.next()?.to_ascii_uppercase();
    let multiplier = match unit.as_str() {
        "B" => 1.0,
        "KB" => 1024.0,
        "MB" => 1024.0_f64.powi(2),
        "GB" => 1024.0_f64.powi(3),
        "TB" => 1024.0_f64.powi(4),
        _ => return None,
    };
    let bytes = amount * multiplier;
    (bytes.is_finite() && bytes >= 0.0 && bytes <= u64::MAX as f64).then_some(bytes.round() as u64)
}

fn walk_entries(value: &Value, out: &mut Vec<CatalogEntry>) {
    match value {
        Value::Object(map) => {
            if let Some(raw_url) = map.get("download_url").and_then(Value::as_str) {
                if let Ok(url) = percent_encode_url(raw_url) {
                    let id = ["id", "_id", "item_id"]
                        .iter()
                        .find_map(|k| {
                            map.get(*k).and_then(|v| {
                                v.as_str()
                                    .map(str::to_owned)
                                    .or_else(|| v.as_u64().map(|n| n.to_string()))
                            })
                        })
                        .unwrap_or_default();
                    let title = ["title", "name"]
                        .iter()
                        .find_map(|k| map.get(*k).and_then(Value::as_str))
                        .unwrap_or("")
                        .trim()
                        .to_owned();
                    let version = map
                        .get("version")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .or_else(|| version_from_url(&url));
                    let size = map
                        .get("size")
                        .and_then(Value::as_u64)
                        .or_else(|| size_from_description(map.get("description")?));
                    let sha256 = map.get("sha256").and_then(Value::as_str).map(str::to_owned);
                    if !id.is_empty() && !title.is_empty() {
                        out.push(CatalogEntry {
                            id,
                            title,
                            url,
                            version,
                            size,
                            sha256,
                        });
                    }
                }
            }
            for v in map.values() {
                walk_entries(v, out);
            }
        }
        Value::Array(values) => {
            for v in values {
                walk_entries(v, out);
            }
        }
        _ => {}
    }
}

fn version_from_url(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let path = parsed.path();
    let filename = path
        .rsplit('/')
        .next()?
        .rsplit_once('.')
        .map_or(path.rsplit('/').next()?, |(stem, _)| stem);
    for (index, _) in filename.match_indices(['_', '-']) {
        let token = &filename[index + 1..];
        let candidate: String = token
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        let mut parts = candidate.split('.');
        if parts
            .next()
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            && parts.clone().count() > 0
            && parts.all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        {
            return Some(candidate);
        }
    }
    None
}

fn walk_driver_views(value: &Value, out: &mut Vec<CatalogEntry>) {
    match value {
        Value::Object(map) => {
            if map.get("view_type").and_then(Value::as_str) == Some("driver_info") {
                walk_entries(value, out);
                return;
            }
            for v in map.values() {
                walk_driver_views(v, out);
            }
        }
        Value::Array(values) => {
            for v in values {
                walk_driver_views(v, out);
            }
        }
        _ => {}
    }
}

fn verified_inf_version(model: &str, id: &str) -> Option<&'static str> {
    // Values verified against the package INF DriverVer entries; see
    // PORTAL-DRIVER-VERSIONS.md. Do not infer versions from CDN metadata.
    match (model, id) {
        ("TM2424", "1516") => Some("25.0.0.9"),
        ("TM2424", "1517") => Some("10.1.56.27"),
        _ => None,
    }
}

fn apply_verified_inf_versions(model: &str, entries: &mut [CatalogEntry]) {
    for entry in entries {
        if entry.version.is_none() {
            entry.version = verified_inf_version(model, &entry.id).map(str::to_owned);
        }
    }
}

fn parse_catalog_html(html: &str) -> HardwareResult<Vec<CatalogEntry>> {
    if html.len() > PAGE_LIMIT {
        return Err(catalog_err("Página excede o limite de 2 MiB"));
    }
    let data = page_data_slice(html)?;
    let value: Value =
        serde_json::from_str(data).map_err(|e| catalog_err(format!("PageData inválido: {e}")))?;
    let mut entries = Vec::new();
    walk_driver_views(&value, &mut entries);
    let mut seen = std::collections::HashSet::new();
    entries.retain(|entry| seen.insert((entry.id.clone(), entry.url.clone())));
    if entries.is_empty() {
        return Err(catalog_err("PageData sem download_url válido"));
    }
    Ok(entries)
}

fn headers_to_manifest(headers: &reqwest::header::HeaderMap) -> Manifest {
    use reqwest::header::*;
    let text = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    };
    Manifest {
        etag: text(ETAG.as_str()),
        content_length: text(CONTENT_LENGTH.as_str()).and_then(|v| v.parse().ok()),
        content_md5: text("content-md5"),
        last_modified: text(LAST_MODIFIED.as_str()),
    }
}

fn manifest_complete(m: &Manifest) -> bool {
    m.etag.is_some() && m.content_length.is_some() && m.last_modified.is_some()
}

fn update_item_manifest(
    item: &mut DriverCatalogItem,
    current: Manifest,
    previous: Option<&DriverCatalogItem>,
) {
    let old = previous.map(|p| Manifest {
        etag: p.etag.clone(),
        content_length: p.content_length,
        content_md5: p.content_md5.clone(),
        last_modified: p.last_modified.clone(),
    });
    item.manifest_state = if !manifest_complete(&current) {
        "unconfirmed".into()
    } else if old.as_ref() == Some(&current) {
        "confirmed".into()
    } else if old.is_some() {
        "changed".into()
    } else {
        "unconfirmed".into()
    };
    item.etag = current.etag;
    item.content_length = current.content_length;
    item.content_md5 = current.content_md5;
    item.last_modified = current.last_modified;
}

fn apply_manifest_probe<F>(
    item: &mut DriverCatalogItem,
    previous: Option<&DriverCatalogItem>,
    probe: F,
) where
    F: FnOnce(&str) -> HardwareResult<Manifest>,
{
    match probe(&item.url) {
        Ok(manifest) => update_item_manifest(item, manifest, previous),
        Err(_) => item.manifest_state = "unconfirmed_error".into(),
    }
}

fn stale_catalog(mut catalog: DriverCatalog, reason: impl Into<String>) -> DriverCatalog {
    catalog.state = DriverCatalogState::Stale;
    catalog.reason = Some(reason.into());
    catalog
}

fn cached_catalog(slug: &str) -> Option<DriverCatalog> {
    let store = crate::util::state_store::driver_catalog_store().ok()?;
    let value = store.load().ok()??;
    let cached = serde_json::from_value::<DriverCatalog>(value.get(slug)?.clone()).ok()?;
    if cached.model.as_deref() != Some(slug) || cached.items.is_empty() {
        return None;
    }
    Some(cached)
}

pub fn get_driver_catalog() -> DriverCatalog {
    let Some(model) = local_model() else {
        return DriverCatalog::failed(None, "Não foi possível ler Win32_BaseBoard.Product");
    };
    if !valid_model_slug(&model) {
        return DriverCatalog::failed(Some(model), "Slug de modelo inválido");
    }
    match cached_catalog(&model) {
        Some(c) => {
            let reason = c
                .last_refresh_result
                .as_ref()
                .filter(|result| result.status == "failed")
                .and_then(|result| result.reason.clone())
                .unwrap_or_else(|| {
                    "Catálogo em cache; última atualização não confirmada nesta sessão".into()
                });
            stale_catalog(c, reason)
        }
        None => DriverCatalog {
            model: Some(model),
            state: DriverCatalogState::Empty,
            items: vec![],
            source: None,
            fetched_at: None,
            reason: None,
            last_refresh_attempt: None,
            last_refresh_result: None,
        },
    }
}

#[cfg(windows)]
fn local_model() -> Option<String> {
    let rows: Vec<HashMap<String, wmi::Variant>> = crate::hw::wmi_cache::with_cimv2(|wmi| {
        Ok(wmi.raw_query("SELECT Product FROM Win32_BaseBoard")?)
    })
    .ok()?;
    rows.first()?.get("Product").and_then(|v| {
        if let wmi::Variant::String(s) = v {
            Some(s.trim().to_owned())
        } else {
            None
        }
    })
}
#[cfg(not(windows))]
fn local_model() -> Option<String> {
    None
}

pub async fn refresh_driver_catalog() -> DriverCatalog {
    let Some(model) = local_model() else {
        return DriverCatalog::failed(None, "Não foi possível ler Win32_BaseBoard.Product");
    };
    if !valid_model_slug(&model) {
        return DriverCatalog::failed(Some(model), "Slug de modelo inválido");
    }
    let previous = cached_catalog(&model);
    let attempt = now_epoch();
    match fetch_and_parse(&model, previous.as_ref()).await {
        Ok(mut catalog) => {
            record_refresh_result(&mut catalog, attempt, "ok", None);
            if let Err(e) = write_cache(&model, &catalog) {
                log::warn!("Não foi possível guardar cache do catálogo de drivers: {e}");
            }
            catalog
        }
        Err(reason) => {
            let reason = reason.to_string();
            let mut catalog = previous.map_or_else(
                || DriverCatalog::failed(Some(model.clone()), reason.clone()),
                |cached| stale_catalog(cached, reason.clone()),
            );
            record_refresh_result(&mut catalog, attempt, "failed", Some(reason));
            if let Err(e) = write_cache(&model, &catalog) {
                log::warn!("Não foi possível guardar resultado da atualização do catálogo: {e}");
            }
            catalog
        }
    }
}

async fn bounded_body(mut response: reqwest::Response) -> HardwareResult<Vec<u8>> {
    if response
        .content_length()
        .is_some_and(|n| n > PAGE_LIMIT as u64)
    {
        return Err(catalog_err("Resposta excede o limite de 2 MiB"));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| catalog_err(e.to_string()))?
    {
        if body.len().saturating_add(chunk.len()) > PAGE_LIMIT {
            return Err(catalog_err("Resposta excede o limite de 2 MiB"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

async fn load_catalog_page<F, Fut>(
    model: &str,
    mut get: F,
) -> Result<(Vec<CatalogEntry>, String), String>
where
    F: FnMut(String, Option<String>) -> Fut,
    Fut: Future<Output = Result<(u16, Vec<u8>), String>>,
{
    let page_url = format!("{}{model}", PORTAL);
    let direct = match get(page_url.clone(), None).await {
        Ok((status, body)) if (200..300).contains(&status) => String::from_utf8(body)
            .map_err(|_| "Página do portal não é UTF-8".to_owned())
            .and_then(|html| parse_catalog_html(&html).map_err(|e| e.to_string()))
            .map(|mut items| {
                apply_verified_inf_versions(model, &mut items);
                (items, "portal".to_owned())
            }),
        Ok((status, _)) => Err(format!("Portal HTTP {status}")),
        Err(reason) => Err(format!("Falha no portal: {reason}")),
    };
    let direct_error = match direct {
        Ok(catalog) => return Ok(catalog),
        Err(reason) => reason,
    };
    let fallback = Url::parse_with_params(
        "https://api2.service.order.mi.com/api/get_content",
        &[("page_url", page_url.as_str())],
    )
    .map_err(|e| e.to_string())?;
    let (status, body) = get(fallback.to_string(), Some("https://www.mi.com/".to_owned()))
        .await
        .map_err(|e| format!("{direct_error}; fallback do portal falhou: {e}"))?;
    if !(200..300).contains(&status) {
        return Err(format!("{direct_error}; fallback HTTP {status}"));
    }
    let envelope: Value =
        serde_json::from_slice(&body).map_err(|e| format!("Envelope do fallback inválido: {e}"))?;
    if envelope.get("code").and_then(Value::as_i64) != Some(200) {
        return Err("Fallback do portal não validou o pedido".into());
    }
    let html = envelope
        .get("data")
        .and_then(Value::as_str)
        .ok_or("Fallback sem HTML em data")?;
    let mut entries = parse_catalog_html(html).map_err(|e| e.to_string())?;
    apply_verified_inf_versions(model, &mut entries);
    Ok((entries, "portal_fallback".to_owned()))
}

async fn fetch_and_parse(
    model: &str,
    previous: Option<&DriverCatalog>,
) -> HardwareResult<DriverCatalog> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| catalog_err(e.to_string()))?;
    let (entries, source) = load_catalog_page(model, |url, referer| {
        let client = client.clone();
        async move {
            let mut request = client.get(url).header(reqwest::header::ACCEPT, "text/html");
            if let Some(referer) = referer {
                request = request.header(reqwest::header::REFERER, referer);
            }
            let response = request.send().await.map_err(|e| e.to_string())?;
            let status = response.status().as_u16();
            let body = bounded_body(response).await.map_err(|e| e.to_string())?;
            Ok((status, body))
        }
    })
    .await
    .map_err(catalog_err)?;
    let mut items: Vec<_> = entries
        .into_iter()
        .map(|e| DriverCatalogItem {
            id: e.id,
            title: e.title,
            url: e.url,
            version: e.version,
            size: e.size,
            sha256: e.sha256,
            manifest_state: "unconfirmed".into(),
            ..Default::default()
        })
        .collect();
    for item in &mut items {
        let response = client
            .head(&item.url)
            .timeout(Duration::from_secs(12))
            .send()
            .await;
        match response {
            Ok(response) if response.status().is_success() => {
                let old = previous.and_then(|c| {
                    c.items
                        .iter()
                        .find(|p| p.id == item.id && p.url == item.url)
                });
                apply_manifest_probe(item, old, |_| Ok(headers_to_manifest(response.headers())));
            }
            Ok(response) => {
                item.manifest_state = format!("unconfirmed_http_{}", response.status().as_u16())
            }
            Err(_) => item.manifest_state = "unconfirmed_error".into(),
        }
    }
    Ok(DriverCatalog {
        model: Some(model.to_owned()),
        state: DriverCatalogState::Ready,
        items,
        source: Some(source),
        fetched_at: Some(now_epoch()),
        reason: None,
        last_refresh_attempt: None,
        last_refresh_result: None,
    })
}

fn record_refresh_result(
    catalog: &mut DriverCatalog,
    attempt: u64,
    status: &str,
    reason: Option<String>,
) {
    catalog.last_refresh_attempt = Some(attempt);
    catalog.last_refresh_result = Some(DriverCatalogRefreshResult {
        status: status.to_owned(),
        reason,
    });
}

fn write_cache(model: &str, catalog: &DriverCatalog) -> HardwareResult<()> {
    let store =
        crate::util::state_store::driver_catalog_store().map_err(|e| catalog_err(e.to_string()))?;
    write_cache_to(&store, model, catalog)
}

fn write_cache_to(
    store: &crate::util::state_store::Store<Value>,
    model: &str,
    catalog: &DriverCatalog,
) -> HardwareResult<()> {
    let mut catalogs = match store.load().map_err(|e| catalog_err(e.to_string()))? {
        Some(Value::Object(map)) => map,
        _ => serde_json::Map::new(),
    };
    catalogs.insert(
        model.to_owned(),
        serde_json::to_value(catalog).map_err(|e| catalog_err(e.to_string()))?,
    );
    store
        .save(&Value::Object(catalogs))
        .map_err(|e| catalog_err(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn inline_fixture() -> String {
        let items: Vec<_> = (0..24).map(|i| serde_json::json!({
            "id": 1501 + i, "title": if i == 5 { "应用软件 { nome }" } else { "Driver" },
            "description": "389.41 KB",
            "download_url": if i == 5 { "https://cdn.cnbj1.fds.api.mi-img.com/driver/应用软件.zip".to_owned() } else { format!("https://cdn.cnbj1.fds.api.mi-img.com/driver/{i}.zip") }
        })).collect();
        let value = serde_json::json!({"main_body":{"section":[{"view_type":"driver_info","body":{"section":[{"items":items}]}}]}});
        format!("<script>var $GLOBAL_PAGE = {{ PageData: {value}, curId: 579 }};</script>")
    }

    #[tokio::test]
    async fn fallback_transport_is_injected_and_403_429_remain_errors() {
        let envelope = serde_json::json!({"code": 200, "data": inline_fixture()})
            .to_string()
            .into_bytes();
        let mut replies = vec![Ok((403, vec![])), Ok((200, envelope))].into_iter();
        let (items, source) = load_catalog_page("TM2424", |url, referer| {
            if url.starts_with("https://api2.service.order.mi.com/") {
                assert_eq!(referer.as_deref(), Some("https://www.mi.com/"));
            } else {
                assert!(url.starts_with(PORTAL));
                assert!(referer.is_none());
            }
            std::future::ready(replies.next().expect("fixture response"))
        })
        .await
        .unwrap();
        assert_eq!(items.len(), 24);
        assert_eq!(source, "portal_fallback");

        let mut replies = vec![Ok((429, vec![])), Ok((429, vec![]))].into_iter();
        let error = load_catalog_page("TM2424", |_, _| {
            std::future::ready(replies.next().expect("fixture response"))
        })
        .await
        .unwrap_err();
        assert!(error.contains("Portal HTTP 429"));
        assert!(error.contains("fallback HTTP 429"));
    }

    #[test]
    fn verified_inf_versions_fill_only_missing_tm2424_versions() {
        assert_eq!(verified_inf_version("TM2424", "1516"), Some("25.0.0.9"));
        assert_eq!(verified_inf_version("TM2424", "1517"), Some("10.1.56.27"));
        assert_eq!(verified_inf_version("TM2424", "1504"), None);
        assert_eq!(verified_inf_version("P52", "1516"), None);

        let mut entries = vec![
            CatalogEntry {
                id: "1516".into(),
                title: "IOT".into(),
                url: "https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/Drive/IOT/IOT.zip".into(),
                version: None,
                size: None,
                sha256: None,
            },
            CatalogEntry {
                id: "1517".into(),
                title: "Chipset".into(),
                url: "https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/Drive/01.Intel_Chipset/01.Intel_Chipset.zip".into(),
                version: Some("10.1.56.27".into()),
                size: None,
                sha256: None,
            },
            CatalogEntry {
                id: "1504".into(),
                title: "App store".into(),
                url: "https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/APP/MIAppStore/MIAppStore.zip".into(),
                version: None,
                size: None,
                sha256: None,
            },
        ];
        apply_verified_inf_versions("TM2424", &mut entries);
        assert_eq!(entries[0].version.as_deref(), Some("25.0.0.9"));
        assert_eq!(entries[1].version.as_deref(), Some("10.1.56.27"));
        assert_eq!(entries[2].version, None);
    }

    #[test]
    fn cached_item_without_sha256_deserializes_as_missing() {
        let item: DriverCatalogItem = serde_json::from_value(
            serde_json::json!({"id": "1", "title": "Driver", "url": "https://mi.com/a.zip", "manifest_state": "unconfirmed"}),
        )
        .unwrap();
        assert_eq!(item.sha256, None);
    }

    #[test]
    fn accepts_model_slug_and_rejects_untrusted_values() {
        assert!(valid_model_slug("TM2424"));
        assert!(!valid_model_slug("TM/2424"));
        assert!(!valid_model_slug("abc"));
        assert!(!valid_model_slug("TM2424;curl"));
    }
    #[test]
    fn balanced_parser_ignores_braces_inside_strings_and_encodes_cjk() {
        let html = inline_fixture();
        let items = parse_catalog_html(&html).unwrap();
        assert_eq!(items.len(), 24);
        assert!(items.iter().all(|item| item.sha256.is_none()));
        assert!(items.iter().any(|item| item.title == "应用软件 { nome }"
            && item.url.contains("%E5%BA%94%E7%94%A8%E8%BD%AF%E4%BB%B6")));
    }
    #[test]
    fn parser_preserves_optional_manifest_sha256() {
        let value = serde_json::json!({"section": [{"view_type": "driver_info", "body": {"items": [{"download_url": "https://cdn.cnbj1.fds.api.mi-img.com/a.zip", "id": "1", "title": "Driver", "sha256": "ab12"}]}}]});
        let html = format!("PageData: {value}");
        let items = parse_catalog_html(&html).unwrap();
        assert_eq!(items[0].sha256.as_deref(), Some("ab12"));
    }

    #[test]
    fn empty_or_error_pages_are_failures_not_empty_catalogs() {
        assert!(parse_catalog_html("<html>Access Denied</html>").is_err());
        assert!(parse_catalog_html("<script>PageData = {\"items\":[]}</script>").is_err());
    }
    #[test]
    fn manifest_etag_change_is_not_confirmed_or_a_version() {
        let old = DriverCatalogItem {
            id: "1506".into(),
            url: "url".into(),
            etag: Some("old".into()),
            content_length: Some(10),
            last_modified: Some("date".into()),
            ..Default::default()
        };
        let mut item = old.clone();
        item.version = None;
        apply_manifest_probe(&mut item, Some(&old), |url| {
            assert_eq!(url, "url");
            Ok(Manifest {
                etag: Some("new".into()),
                content_length: Some(10),
                content_md5: None,
                last_modified: Some("date".into()),
            })
        });
        assert_eq!(item.manifest_state, "changed");
        assert_eq!(item.version, None);
    }
    #[test]
    fn network_failure_persists_stale_result_without_erasing_cached_items() {
        let root = std::env::temp_dir().join(format!("driver-catalog-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create test store root");
        let store = crate::util::state_store::driver_catalog_store_in(&root);
        let cached = DriverCatalog {
            model: Some("TM2424".into()),
            state: DriverCatalogState::Ready,
            items: vec![DriverCatalogItem {
                id: "known-driver".into(),
                ..Default::default()
            }],
            source: Some("portal".into()),
            fetched_at: Some(123),
            reason: None,
            last_refresh_attempt: None,
            last_refresh_result: None,
        };
        write_cache_to(&store, "TM2424", &cached).expect("write valid cache");

        let mut stale = stale_catalog(cached, "Falha de rede: timeout");
        record_refresh_result(
            &mut stale,
            456,
            "failed",
            Some("Falha de rede: timeout".into()),
        );
        write_cache_to(&store, "TM2424", &stale).expect("persist refresh failure");

        let persisted = store.load().expect("load state").expect("cached catalog");
        let catalog: DriverCatalog = serde_json::from_value(persisted["TM2424"].clone()).unwrap();
        assert_eq!(catalog.state, DriverCatalogState::Stale);
        assert_eq!(catalog.items.len(), 1);
        assert_eq!(catalog.items[0].id, "known-driver");
        assert_eq!(catalog.reason.as_deref(), Some("Falha de rede: timeout"));
        assert_eq!(catalog.last_refresh_attempt, Some(456));
        assert_eq!(catalog.last_refresh_result.unwrap().status, "failed");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cached_catalog_becomes_stale_without_losing_its_timestamp() {
        let c = DriverCatalog {
            model: Some("TM2424".into()),
            state: DriverCatalogState::Ready,
            items: vec![DriverCatalogItem::default()],
            source: Some("portal".into()),
            fetched_at: Some(123),
            reason: None,
            last_refresh_attempt: None,
            last_refresh_result: None,
        };
        let c = stale_catalog(c, "HTTP 429");
        assert_eq!(c.fetched_at, Some(123));
        assert_eq!(c.state, DriverCatalogState::Stale);
    }
}
