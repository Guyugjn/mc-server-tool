//! 镜像优先、官方备用；退避和全局额度始终由统一客户端管理。

use super::{ModrinthSource, SITE, cancelled};
use crate::inconclusive_kind;
use serde::de::DeserializeOwned;
use triage_core::{Evidence, EvidenceKind};
use triage_net::{FetchOutcome, HttpClient, throttle::InflightTicket};

pub(super) struct Fetched<T> {
    pub(super) data: T,
    url: String,
    notes: Vec<String>,
}

impl<T> Fetched<T> {
    pub(super) fn attach(&self, mut evidence: Evidence) -> Evidence {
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
        complete: F,
    ) -> Result<Option<Fetched<T>>, Evidence> {
        let mut legacy = None;
        let mut notes = Vec::new();
        let mut failure = None;
        for (index, base) in [&self.mirror, &self.official].into_iter().enumerate() {
            if ticket.is_closed() {
                return Err(cancelled());
            }
            let url = format!("{}{path}", base.trim_end_matches('/'));
            // 两个传输端点共用来源限额，避免回退放大用户设定的并发。
            let response = http
                .get_json_versioned_with_ticket::<T>(
                    SITE,
                    "modrinth-schema-v3",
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
                    if index == 1 || complete(&data) {
                        return Ok(Some(Fetched { data, url, notes }));
                    }
                    notes.push(format!(
                        "{endpoint}缺少所需字段或文件身份未通过，已尝试官方备用"
                    ));
                    legacy = Some(Fetched {
                        data,
                        url,
                        notes: Vec::new(),
                    });
                }
                Ok(FetchOutcome::NotFound) => notes.push(format!("{endpoint}未找到此记录")),
                Ok(FetchOutcome::RateLimited { retry_after }) => {
                    notes.push(format!(
                        "{endpoint}：{}",
                        triage_net::rate_limit_reason(retry_after)
                    ));
                    failure = Some(EvidenceKind::RateLimited);
                }
                Ok(FetchOutcome::Failed(reason)) => {
                    notes.push(format!("{endpoint}请求未完成：{reason}"));
                    failure = Some(EvidenceKind::NetworkError);
                }
                Ok(FetchOutcome::FromCache(_)) => {
                    notes.push(format!("{endpoint}未返回可解析的缓存数据"));
                    failure = Some(EvidenceKind::NetworkError);
                }
                Err(error) => {
                    notes.push(format!("{endpoint}请求异常：{error}"));
                    failure = Some(EvidenceKind::NetworkError);
                }
            }
        }
        if let Some(mut fetched) = legacy {
            fetched.notes = notes;
            return Ok(Some(fetched));
        }
        if let Some(kind) = failure {
            Err(inconclusive_kind(SITE, "Modrinth", kind, notes.join("；")))
        } else {
            Ok(None)
        }
    }
}
