//! Modrinth 数据源：文件哈希优先，镜像与官方共享同一证据身份。

mod batch;
#[cfg(test)]
use crate::file_identity;
#[cfg(test)]
mod test_fixture;
#[cfg(test)]
mod tests;
mod transport;

use async_trait::async_trait;
use serde::Deserialize;
use triage_core::{Confidence, Evidence, EvidenceKind, ModProfile, SideRequirement, text};
use triage_net::{HttpClient, throttle::InflightTicket};

use crate::{ProbeEndpoint, RemoteSource, inconclusive, inconclusive_kind};
use transport::Fetched;

const MIRROR_API: &str = "https://mod.mcimirror.top/modrinth/v2";
const OFFICIAL_API: &str = "https://api.modrinth.com/v2";
const SEARCH_PATH: &str = "/search";
const SITE: &str = "modrinth";
const DIRECT_PROJECT_ATTEMPTS: usize = 3;
const SEARCH_ATTEMPTS: usize = 4;

/// 同一逻辑来源的两个传输端点，不分别参与裁决。
pub struct ModrinthSource {
    bases: [String; 2],
}

impl ModrinthSource {
    pub const PROBE_ENDPOINTS: &'static [ProbeEndpoint; 2] = &[
        ProbeEndpoint {
            site: SITE,
            base: MIRROR_API,
            path: SEARCH_PATH,
            query: "?query=jei&limit=1",
            label: "MCIM 镜像",
        },
        ProbeEndpoint {
            site: SITE,
            base: OFFICIAL_API,
            path: SEARCH_PATH,
            query: "?query=jei&limit=1",
            label: "官方备用",
        },
    ];
}

impl Default for ModrinthSource {
    fn default() -> Self {
        Self {
            bases: Self::PROBE_ENDPOINTS
                .each_ref()
                .map(|endpoint| endpoint.base.into()),
        }
    }
}

#[derive(Debug, Deserialize)]
struct Project {
    #[serde(default)]
    slug: String,
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    environment: Option<Vec<Environment>>,
    #[serde(default)]
    server_side: SideTag,
    #[serde(default)]
    client_side: SideTag,
}

#[derive(Debug, Default, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum SideTag {
    Required,
    Optional,
    Unsupported,
    #[default]
    Unknown,
    #[serde(other)]
    Unrecognized,
}

#[derive(Debug, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Environment {
    ClientOnly,
    ServerOnly,
    DedicatedServerOnly,
    ClientAndServer,
    ServerOnlyClientOptional,
    ClientOnlyServerOptional,
    ClientOrServer,
    ClientOrServerPrefersBoth,
    SingleplayerOnly,
    #[serde(other)]
    Unknown,
}

impl Environment {
    fn requirement(self) -> Option<SideRequirement> {
        match self {
            Self::ClientOnly | Self::SingleplayerOnly => Some(SideRequirement::DisplayOnly),
            Self::ServerOnly
            | Self::DedicatedServerOnly
            | Self::ClientAndServer
            | Self::ServerOnlyClientOptional => Some(SideRequirement::BothSides),
            // 可选服务端与两侧择一均不等于服务端必需，也不等于服务端无效。
            Self::ClientOnlyServerOptional
            | Self::ClientOrServer
            | Self::ClientOrServerPrefersBoth => Some(SideRequirement::ServerOptional),
            Self::Unknown => None,
        }
    }
}

#[derive(Debug, Deserialize)]
struct Version {
    id: String,
    project_id: String,
    #[serde(rename = "version_number")]
    number: String,
    loaders: Vec<String>,
    files: Vec<VersionFile>,
    #[serde(default)]
    environment: Option<Environment>,
    #[serde(default)]
    server_side: SideTag,
    #[serde(default)]
    client_side: SideTag,
}

#[derive(Debug, Deserialize)]
struct VersionFile {
    hashes: FileHashes,
    size: u64,
}

#[derive(Debug, Deserialize)]
struct FileHashes {
    #[serde(default)]
    sha512: String,
}

#[derive(Debug, Deserialize)]
struct SearchHit {
    slug: String,
    title: String,
}

#[derive(Debug, Deserialize)]
struct SearchResponse {
    hits: Vec<SearchHit>,
}

enum SearchAttempt {
    Found(Evidence),
    Near(Evidence),
    NoHit,
    Stop(Evidence),
}

#[async_trait]
impl RemoteSource for ModrinthSource {
    fn id(&self) -> &'static str {
        SITE
    }
    fn label(&self) -> &'static str {
        "Modrinth"
    }

    async fn probe_batch(
        &self,
        profiles: &[ModProfile],
        http: &HttpClient,
    ) -> Vec<Option<Vec<Evidence>>> {
        let context = crate::ProbeContext::new(http, std::sync::Arc::new(|| false));
        self.batch_probe(profiles, http, &context).await
    }

    async fn probe_batch_with_context(
        &self,
        profiles: &[ModProfile],
        http: &HttpClient,
        context: &crate::ProbeContext,
    ) -> Vec<Option<Vec<Evidence>>> {
        self.batch_probe(profiles, http, context).await
    }

    async fn probe(&self, profile: &ModProfile, http: &HttpClient) -> Vec<Evidence> {
        let context = crate::ProbeContext::new(http, std::sync::Arc::new(|| false));
        self.probe_with_context(profile, http, &context).await
    }

    async fn probe_with_context(
        &self,
        profile: &ModProfile,
        http: &HttpClient,
        context: &crate::ProbeContext,
    ) -> Vec<Evidence> {
        let ticket = context.ticket.clone();
        if ticket.is_closed() {
            return vec![cancelled()];
        }
        let hash = match context.sha512(profile).await {
            Ok(hash) => hash,
            Err(reason) => {
                return vec![inconclusive_kind(
                    SITE,
                    "Modrinth",
                    EvidenceKind::LocalError,
                    reason,
                )];
            }
        };
        if context.is_cancelled() {
            return vec![cancelled()];
        }
        if context.modrinth_missing(&hash) {
            return self.after_hash_miss(http, profile, &ticket).await;
        }
        match self.version_by_hash(http, profile, &hash, &ticket).await {
            Ok(Some(evidence)) | Err(evidence) => vec![evidence],
            Ok(None) => self.after_hash_miss(http, profile, &ticket).await,
        }
    }
}

impl ModrinthSource {
    async fn version_by_hash(
        &self,
        http: &HttpClient,
        profile: &ModProfile,
        hash: &str,
        ticket: &InflightTicket,
    ) -> Result<Option<Evidence>, Evidence> {
        let path = format!("/version_file/{hash}?algorithm=sha512");
        let fetched = self
            .fetch::<Version, _>(http, &path, hash, ticket, true, |version| {
                version_matches(version, hash, profile) && version.environment.is_some()
            })
            .await?;
        let Some(fetched) = fetched else {
            return Ok(None);
        };
        if !fetched.official {
            return Ok(Some(fetched.attach(inconclusive(
                SITE,
                "Modrinth",
                "镜像结果只作线索",
            ))));
        }
        if !version_matches(&fetched.data, hash, profile) {
            return Ok(Some(fetched.attach(inconclusive(
                SITE,
                "Modrinth",
                "哈希查询的版本、文件大小或加载器身份不一致，未采信侧别声明",
            ))));
        }
        let evidence = version_side_evidence(
            &fetched.data,
            profile.loader,
            "官方已通过 SHA-512 核实文件身份",
        );
        let mirror = fetched
            .mirror
            .as_ref()
            .filter(|version| {
                version.environment.is_some() && version_matches(version, hash, profile)
            })
            .and_then(version_requirement);
        Ok(Some(fetched.attach(keep_uncontested(evidence, mirror))))
    }

    async fn after_hash_miss(
        &self,
        http: &HttpClient,
        profile: &ModProfile,
        ticket: &InflightTicket,
    ) -> Vec<Evidence> {
        let mut evidence = self.by_name(http, profile, ticket).await;
        evidence.insert(
            0,
            inconclusive_kind(
                SITE,
                "Modrinth",
                EvidenceKind::NotFound,
                "镜像与官方均未收录此文件哈希；已回退名称核查，不能确认当前文件版本",
            ),
        );
        evidence
    }

    async fn by_name(
        &self,
        http: &HttpClient,
        profile: &ModProfile,
        ticket: &InflightTicket,
    ) -> Vec<Evidence> {
        let mut queries = text::query_candidates(
            &profile.display_name,
            &profile.mod_id,
            &profile.file_name,
            &[],
        );
        queries.retain(|query| {
            query.chars().count() > 2
                || is_same_identity(query, [&profile.display_name, &profile.mod_id])
        });
        if queries.is_empty() {
            return vec![inconclusive(SITE, "Modrinth", "没有可用的查询词")];
        }
        let mut attempted = std::collections::BTreeSet::new();
        // 空路径和同一路径的不同写法不占直查预算，搜索词仍保留各自的原始写法。
        let direct = queries
            .iter()
            .filter_map(|query| {
                let slug = slugify(query);
                (!slug.is_empty() && attempted.insert(slug.clone())).then_some((query, slug))
            })
            .take(DIRECT_PROJECT_ATTEMPTS);
        for (query, slug) in direct {
            let fetched = self
                .fetch::<Project, _>(
                    http,
                    &format!("/project/{slug}"),
                    &profile.version,
                    ticket,
                    true,
                    |project| {
                        project.environment.is_some()
                            && identity_matches(project, query)
                            && project_matches_identity(
                                project,
                                &profile.display_name,
                                &profile.mod_id,
                            )
                    },
                )
                .await;
            match fetched {
                Ok(Some(project))
                    if identity_matches(&project.data, query)
                        && project_matches_identity(
                            &project.data,
                            &profile.display_name,
                            &profile.mod_id,
                        ) =>
                {
                    return vec![project_evidence(&project, query, profile)];
                }
                Ok(_) => (),
                Err(evidence) => return vec![evidence],
            }
        }
        self.search(http, &queries, profile, ticket).await
    }

    async fn search(
        &self,
        http: &HttpClient,
        queries: &[String],
        profile: &ModProfile,
        ticket: &InflightTicket,
    ) -> Vec<Evidence> {
        let mut near = Vec::new();
        let mut tried = Vec::new();
        for query in queries.iter().take(SEARCH_ATTEMPTS) {
            tried.push(query.as_str());
            match self.search_once(http, query, profile, ticket).await {
                SearchAttempt::Found(evidence) | SearchAttempt::Stop(evidence) => {
                    near.push(evidence);
                    return near;
                }
                SearchAttempt::Near(evidence) => near.push(evidence),
                SearchAttempt::NoHit => (),
            }
        }
        near.push(inconclusive_kind(
            SITE,
            "Modrinth",
            EvidenceKind::NotFound,
            format!("试过「{}」，没有命中可信的精确项目", tried.join("」「")),
        ));
        near
    }

    async fn search_once(
        &self,
        http: &HttpClient,
        query: &str,
        profile: &ModProfile,
        ticket: &InflightTicket,
    ) -> SearchAttempt {
        let path = format!("{SEARCH_PATH}?query={}&limit=5", form_query(query));
        let response = match self
            .fetch::<SearchResponse, _>(http, &path, &profile.version, ticket, false, |_| true)
            .await
        {
            Ok(Some(response)) => response,
            Ok(None) => return SearchAttempt::NoHit,
            Err(evidence) => return SearchAttempt::Stop(evidence),
        };
        let Some(best) = exact_search_hit(&response.data.hits, query) else {
            if let Some(near) = fuzzy_search_hit(&response.data.hits, query) {
                return SearchAttempt::Near(response.attach(inconclusive(
                    SITE,
                    "Modrinth",
                    format!(
                        "搜索「{query}」只找到相近项目「{}」，仅作提示，继续核查后续查询词",
                        near.title
                    ),
                )));
            }
            return SearchAttempt::NoHit;
        };
        let detail = match self
            .fetch::<Project, _>(
                http,
                &format!("/project/{}", modrinth_path_segment(&best.slug)),
                &profile.version,
                ticket,
                true,
                |project| {
                    project.slug == best.slug
                        && project.environment.is_some()
                        && identity_matches(project, query)
                        && project_matches_identity(project, &profile.display_name, &profile.mod_id)
                },
            )
            .await
        {
            Ok(Some(detail)) => detail,
            Ok(None) => return SearchAttempt::NoHit,
            Err(evidence) => return SearchAttempt::Stop(evidence),
        };
        if detail.data.slug != best.slug
            || !identity_matches(&detail.data, query)
            || !project_matches_identity(&detail.data, &profile.display_name, &profile.mod_id)
        {
            return SearchAttempt::Near(detail.attach(inconclusive(
                SITE,
                "Modrinth",
                "搜索结果与原始模组身份不一致，继续核查后续查询词",
            )));
        }
        SearchAttempt::Found(project_evidence(&detail, query, profile))
    }
}

fn cancelled() -> Evidence {
    inconclusive(SITE, "Modrinth", "本次扫描已取消，未继续查询")
}

fn version_matches(version: &Version, hash: &str, profile: &ModProfile) -> bool {
    use triage_core::Loader;
    let loader = match profile.loader {
        Loader::Fabric => "fabric",
        Loader::Quilt => "quilt",
        Loader::Forge => "forge",
        Loader::NeoForge => "neoforge",
        Loader::Unknown => "",
    };
    !version.id.is_empty()
        && !version.project_id.is_empty()
        && version.files.iter().any(|file| {
            file.hashes.sha512.eq_ignore_ascii_case(hash) && file.size == profile.file_size
        })
        && (loader.is_empty() || version.loaders.iter().any(|value| value == loader))
}

fn legacy_requirement(server: SideTag, client: SideTag) -> Option<SideRequirement> {
    match (server, client) {
        (SideTag::Unrecognized, _) | (_, SideTag::Unrecognized) => None,
        (SideTag::Required, _) => Some(SideRequirement::BothSides),
        (SideTag::Optional, _) => Some(SideRequirement::ServerOptional),
        (SideTag::Unsupported, SideTag::Required | SideTag::Optional) => {
            Some(SideRequirement::DisplayOnly)
        }
        _ => None,
    }
}

fn environment_requirement(
    environment: Option<Environment>,
    server: SideTag,
    client: SideTag,
) -> Option<SideRequirement> {
    let Some(environment) = environment else {
        return legacy_requirement(server, client);
    };
    let requirement = environment.requirement()?;
    legacy_compatible(environment, server, client).then_some(requirement)
}

/// 缺省或平台的 unknown 不否定新环境；未识别的新取值不能冒充缺失字段。
fn legacy_compatible(environment: Environment, server: SideTag, client: SideTag) -> bool {
    use Environment as E;
    use SideTag as S;
    match environment {
        E::ClientOnly | E::SingleplayerOnly => {
            matches!(server, S::Unsupported | S::Unknown)
                && matches!(client, S::Required | S::Unknown)
        }
        E::ServerOnly | E::DedicatedServerOnly => {
            matches!(server, S::Required | S::Unknown)
                && matches!(client, S::Unsupported | S::Optional | S::Unknown)
        }
        E::ClientAndServer => {
            matches!(server, S::Required | S::Unknown) && matches!(client, S::Required | S::Unknown)
        }
        E::ServerOnlyClientOptional => {
            matches!(server, S::Required | S::Unknown) && matches!(client, S::Optional | S::Unknown)
        }
        E::ClientOnlyServerOptional => {
            matches!(server, S::Optional | S::Unknown) && matches!(client, S::Required | S::Unknown)
        }
        E::ClientOrServer | E::ClientOrServerPrefersBoth => {
            matches!(server, S::Optional | S::Unknown) && matches!(client, S::Optional | S::Unknown)
        }
        E::Unknown => false,
    }
}

fn aggregate_requirement(project: &Project) -> Option<SideRequirement> {
    let Some(environments) = &project.environment else {
        return legacy_requirement(project.server_side, project.client_side);
    };
    let first = environments.first()?.requirement()?;
    environments
        .iter()
        .all(|environment| {
            environment.requirement() == Some(first)
                && legacy_compatible(*environment, project.server_side, project.client_side)
        })
        .then_some(first)
}

fn environment_explanation(
    requirement: Option<SideRequirement>,
    environments: &[Environment],
) -> &'static str {
    match (requirement, environments) {
        (Some(SideRequirement::ServerOptional), []) => "旧环境字段明确标记服务端可选",
        (Some(SideRequirement::ServerOptional), [Environment::ClientOnlyServerOptional]) => {
            "客户端使用，服务端可选装配"
        }
        (Some(SideRequirement::ServerOptional), [Environment::ClientOrServer]) => {
            "客户端或服务端可独立使用，服务端可选装配"
        }
        (Some(SideRequirement::ServerOptional), [Environment::ClientOrServerPrefersBoth]) => {
            "客户端或服务端可独立使用，服务端可选，推荐双端安装"
        }
        (Some(SideRequirement::ServerOptional), _) => "项目公布的各环境均为服务端可选",
        (Some(_), []) => "缺少新环境字段，依据明确的旧侧别字段判断",
        (Some(SideRequirement::DisplayOnly), _) => "环境声明仅客户端或单人环境，专用服务端无需装配",
        (Some(SideRequirement::BothSides), _) => "环境声明服务端必需，建议保留到服务端",
        _ => "环境缺失、未知或新旧字段冲突，无法确定服务端需求",
    }
}

fn version_side_evidence(
    version: &Version,
    loader: triage_core::Loader,
    operation: &str,
) -> Evidence {
    let requirement = version_requirement(version);
    let evidence = side_evidence(
        requirement,
        format!(
            "{operation}：项目 {}，版本 {}（{}）；{}",
            version.project_id,
            version.number,
            version.id,
            environment_explanation(requirement, version.environment.as_slice())
        ),
        Confidence::Verified,
    );
    if requirement.is_some()
        && loader != triage_core::Loader::Unknown
        && version.environment.is_some()
    {
        evidence.with_archive_scope()
    } else {
        evidence
    }
}

fn version_requirement(version: &Version) -> Option<SideRequirement> {
    environment_requirement(
        version.environment,
        version.server_side,
        version.client_side,
    )
}

fn keep_uncontested(evidence: Evidence, mirror: Option<SideRequirement>) -> Evidence {
    if matches!((evidence.supports, mirror), (Some(official), Some(hint)) if official != hint) {
        return inconclusive(SITE, "Modrinth", "镜像与官方的侧别声明不一致，保留待确认");
    }
    evidence
}

fn project_evidence(fetched: &Fetched<Project>, query: &str, profile: &ModProfile) -> Evidence {
    if !fetched.official {
        return fetched.attach(inconclusive(SITE, "Modrinth", "镜像项目结果只作线索"));
    }
    let mirror = fetched
        .mirror
        .as_ref()
        .filter(|project| {
            project.slug == fetched.data.slug
                && identity_matches(project, query)
                && project_matches_identity(project, &profile.display_name, &profile.mod_id)
        })
        .and_then(aggregate_requirement);
    fetched.attach(keep_uncontested(from_project(&fetched.data, query), mirror))
}

fn side_evidence(
    requirement: Option<SideRequirement>,
    rationale: String,
    decisive_confidence: Confidence,
) -> Evidence {
    let confidence = if requirement.is_some() {
        decisive_confidence
    } else {
        Confidence::Hint
    };
    Evidence::new(SITE, "Modrinth", requirement, confidence, rationale)
}

fn from_project(project: &Project, matched_query: &str) -> Evidence {
    if !identity_matches(project, matched_query) {
        return inconclusive(SITE, "Modrinth", "项目身份无法确认");
    }
    let requirement = aggregate_requirement(project);
    let mut evidence = side_evidence(
        requirement,
        format!(
            "{}（{}）；这是项目级聚合声明，未核实当前文件版本",
            environment_explanation(
                requirement,
                project.environment.as_deref().unwrap_or_default()
            ),
            project.title
        ),
        Confidence::Probable,
    );
    if !project.description.is_empty() {
        evidence.rationale.push_str(&format!(
            "；项目描述：{}",
            text::truncate_chars(&project.description, 80)
        ));
    }
    evidence
}

fn exact_search_hit<'a>(hits: &'a [SearchHit], query: &str) -> Option<&'a SearchHit> {
    let mut matching = hits
        .iter()
        .filter(|hit| is_same_identity(query, [&hit.slug, &hit.title]));
    let first = matching.next()?;
    if first.slug.is_empty() || matching.any(|hit| hit.slug != first.slug) {
        None
    } else {
        Some(first)
    }
}

/// 仅精确名称可确认项目身份；相近名称不能提供侧别投票。
fn is_same_identity<'a>(query: &str, names: impl IntoIterator<Item = &'a String>) -> bool {
    names
        .into_iter()
        .any(|name| text::name_relation(query, name) == text::NameMatch::Exact)
}

fn fuzzy_search_hit<'a>(hits: &'a [SearchHit], query: &str) -> Option<&'a SearchHit> {
    let mut matching = hits.iter().filter(|hit| {
        [&hit.slug, &hit.title]
            .iter()
            .any(|name| text::name_relation(query, name) == text::NameMatch::Fuzzy)
    });
    let first = matching.next()?;
    if first.slug.is_empty() || matching.any(|hit| hit.slug != first.slug) {
        None
    } else {
        Some(first)
    }
}

fn identity_matches(project: &Project, query: &str) -> bool {
    is_same_identity(query, [&project.slug, &project.title])
}

fn project_matches_identity(project: &Project, display_name: &str, mod_id: &str) -> bool {
    if text::is_searchable(display_name) {
        identity_matches(project, display_name)
    } else {
        text::is_searchable(mod_id) && identity_matches(project, mod_id)
    }
}

fn slugify(input: &str) -> String {
    text::fold(input)
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

use crate::url_encoding::{form_query, modrinth_path_segment};
