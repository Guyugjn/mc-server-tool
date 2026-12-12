//! 镜像可提供线索，官方独立确认侧别；请求使用同一限流与取消边界。

use super::{ModrinthSource, SITE, cancelled};
use crate::{FetchFailure, fetch_failure, inconclusive_kind};
use serde::de::DeserializeOwned;
use triage_core::{Confidence, Evidence, EvidenceKind, model::EvidenceScope};
use triage_net::{FetchOutcome, HttpClient, throttle::InflightTicket};

pub(super) struct Fetched<T> {
    pub(super) data: T,
    url: String,
    notes: Vec<String>,
    pub(super) official: bool,
    pub(super) mirror: Option<T>,
    failure: Option<EvidenceKind>,
}

impl<T> Fetched<T> {
    pub(super) fn attach(&self, mut evidence: Evidence) -> Evidence {
        if !self.official {
            evidence.supports = None;
            evidence.confidence = Confidence::Hint;
            evidence.scope = EvidenceScope::Unspecified;
            if let Some(kind) = self.failure {
                evidence.kind = kind;
            }
        }
        evidence.reference = Some(self.url.clone());
        evidence
            .rationale
            .push_str(&format!("；实际端点：{}", self.url));
        if !self.notes.is_empty() {
            evidence
                .rationale
                .push_str(&format!("；{}", self.notes.join("；")));
        }
        evidence
    }
}

impl ModrinthSource {
    pub(super) async fn fetch<T: DeserializeOwned, F: Fn(&T) -> bool>(
        &self,
        http: &HttpClient,
        path: &str,
        version: &str,
        ticket: &InflightTicket,
        needs_authority: bool,
        complete: F,
    ) -> Result<Option<Fetched<T>>, Evidence> {
        let mut mirror = None;
        let mut notes = Vec::new();
        let mut failure = None;
        for (index, base) in self.bases.iter().enumerate() {
            if ticket.is_closed() {
                return Err(cancelled());
            }
            let url = format!("{}{path}", base.trim_end_matches('/'));
            // 两个传输端点共用来源限额，避免回退放大用户设定的并发。
            let response = http
                .get_json_versioned_with_ticket::<T>(
                    SITE,
                    if index == 0 {
                        "modrinth-schema-v3"
                    } else {
                        "modrinth-official-v1"
                    },
                    &url,
                    version,
                    ticket,
                )
                .await;
            if ticket.is_closed() {
                return Err(cancelled());
            }
            let endpoint = if index == 0 {
                "MCIM 镜像"
            } else {
                "Modrinth 官方"
            };
            match response {
                Ok(FetchOutcome::Ok(data)) => {
                    if index == 1 {
                        return Ok(Some(Fetched {
                            data,
                            url,
                            notes,
                            official: true,
                            mirror: mirror.map(|(data, _)| data),
                            failure: None,
                        }));
                    }
                    if !needs_authority && complete(&data) {
                        return Ok(Some(Fetched {
                            data,
                            url,
                            notes,
                            official: false,
                            mirror: None,
                            failure: None,
                        }));
                    }
                    notes.push(if complete(&data) {
                        format!("{endpoint}已命中，继续向官方独立核实")
                    } else {
                        format!("{endpoint}缺少所需字段或文件身份未通过，已尝试官方备用")
                    });
                    mirror = Some((data, url));
                }
                Ok(FetchOutcome::FromCache(_)) => {
                    // 缓存里没有可解析的响应体：这段数据不能当真
                    notes.push(format!("{endpoint}未返回可解析的缓存数据"));
                    failure = Some(EvidenceKind::NetworkError);
                }
                other => {
                    let classified = fetch_failure(&other).expect("成功分支已在上方处理");
                    match &classified {
                        // 这个端点没有这条记录，不改写前一个端点的失败性质
                        FetchFailure::NotFound => notes.push(format!("{endpoint}未找到此记录")),
                        FetchFailure::RateLimited { reason } => {
                            notes.push(format!("{endpoint}：{reason}"));
                            failure = Some(classified.kind());
                        }
                        FetchFailure::Failed { reason } => {
                            notes.push(format!("{endpoint}请求未完成：{reason}"));
                            failure = Some(classified.kind());
                        }
                        FetchFailure::Error { message } => {
                            notes.push(format!("{endpoint}请求异常：{message}"));
                            failure = Some(classified.kind());
                        }
                    }
                }
            }
        }
        if let Some((data, url)) = mirror {
            notes.push("仅有镜像线索，未获官方侧别确认".into());
            return Ok(Some(Fetched {
                data,
                url,
                notes,
                official: false,
                mirror: None,
                failure,
            }));
        }
        if let Some(kind) = failure {
            Err(inconclusive_kind(SITE, "Modrinth", kind, notes.join("；")))
        } else {
            Ok(None)
        }
    }
}
