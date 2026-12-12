//! 精确文件批量预取；不完整记录交回单文件路径，不从项目名推断文件身份。

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use serde_json::Value;
use triage_core::{Evidence, EvidenceKind, Loader, ModProfile};
use triage_net::{FetchOutcome, HttpClient};

use super::{
    ModrinthSource, SITE, Version, cancelled, keep_uncontested, version_matches,
    version_requirement, version_side_evidence,
};
use crate::inconclusive_kind;

/// 有界分块同时限制请求正文、单次响应与取消前的哈希工作量。
const BATCH_SIZE: usize = 64;

impl ModrinthSource {
    pub(super) async fn batch_probe(
        &self,
        profiles: &[ModProfile],
        http: &HttpClient,
        context: &crate::ProbeContext,
    ) -> Vec<Option<Vec<Evidence>>> {
        let ticket = context.ticket.clone();
        let started = Instant::now();
        let mut results = vec![None; profiles.len()];
        for (chunk_index, chunk) in profiles.chunks(BATCH_SIZE).enumerate() {
            if context.is_cancelled() {
                break;
            }
            let hashes = context.sha512_batch(chunk).await;
            let offset = chunk_index * BATCH_SIZE;
            let mut pending: BTreeMap<String, Vec<usize>> = BTreeMap::new();
            for (local, hash) in hashes.into_iter().enumerate() {
                let index = offset + local;
                match hash {
                    Ok(hash) if profiles[index].loader != Loader::Unknown => {
                        pending.entry(hash).or_default().push(index);
                    }
                    Err(reason) if !context.is_cancelled() => {
                        results[index] = Some(vec![inconclusive_kind(
                            SITE,
                            "Modrinth",
                            EvidenceKind::LocalError,
                            reason,
                        )]);
                    }
                    Ok(_) | Err(_) => {}
                }
            }
            // 只有镜像与官方各自成功返回完整映射，且两次都没有该键，才跳过后续单哈希查询。
            let mut mirror_missing = BTreeSet::new();
            let mut mirror_side = BTreeMap::new();
            for (endpoint_index, base) in self.bases.iter().enumerate() {
                if pending.is_empty() || context.is_cancelled() {
                    break;
                }
                let requested: BTreeSet<_> = pending.keys().cloned().collect();
                let body = serde_json::json!({"hashes":requested,"algorithm":"sha512"}).to_string();
                let url = format!("{}/version_files", base.trim_end_matches('/'));
                // 按条目保留原始 JSON，单条字段损坏不会吞掉同批其他有效记录。
                let response = http
                    .post_json_versioned_with_ticket::<BTreeMap<String, Value>>(
                        SITE,
                        if endpoint_index == 0 {
                            "modrinth-batch-sha512-v1"
                        } else {
                            "modrinth-batch-official-v1"
                        },
                        &url,
                        &body,
                        &ticket,
                    )
                    .await;
                if context.is_cancelled() {
                    break;
                }
                let records = match response {
                    Ok(FetchOutcome::Ok(records)) => records,
                    Ok(FetchOutcome::RateLimited { retry_after }) => {
                        let reason = triage_net::rate_limit_reason(retry_after);
                        for indices in pending.values() {
                            for &index in indices {
                                results[index] = Some(vec![inconclusive_kind(
                                    SITE,
                                    "Modrinth",
                                    EvidenceKind::RateLimited,
                                    format!("批量接口：{reason}"),
                                )]);
                            }
                        }
                        pending.clear();
                        break;
                    }
                    _ => continue,
                };
                let mut complete_map = true;
                let mut returned = BTreeSet::new();
                for (hash, raw) in records {
                    let Some(indices) = pending.get_mut(&hash) else {
                        complete_map = false;
                        continue;
                    };
                    let Ok(version) = serde_json::from_value::<Version>(raw) else {
                        complete_map = false;
                        continue;
                    };
                    // 缺失可选的环境声明不破坏文件身份，但不能从批量响应直接给出侧别。
                    let mut matched = false;
                    indices.retain(|&index| {
                        let profile = &profiles[index];
                        if !version_matches(&version, &hash, profile) {
                            return true;
                        }
                        matched = true;
                        if version.environment.is_none() {
                            return true;
                        }
                        if endpoint_index == 0 {
                            mirror_side.insert(index, version_requirement(&version));
                            return true;
                        }
                        let mut evidence = keep_uncontested(
                            version_side_evidence(
                                &version,
                                profile.loader,
                                "官方已通过批量 SHA-512 核实文件身份",
                            ),
                            mirror_side.get(&index).copied().flatten(),
                        )
                        .with_reference(&url);
                        evidence.rationale.push_str(&format!("；实际端点：{url}"));
                        results[index] = Some(vec![evidence]);
                        false
                    });
                    complete_map &= matched;
                    returned.insert(hash);
                }
                // 损坏、错配和未请求的记录不影响独立命中，但整份响应不能再证明缺项。
                if complete_map {
                    for hash in pending.keys().filter(|hash| !returned.contains(*hash)) {
                        if endpoint_index == 0 {
                            mirror_missing.insert(hash.clone());
                        } else if mirror_missing.contains(hash) {
                            context.record_modrinth_missing(hash);
                        }
                    }
                }
                pending.retain(|_, indices| !indices.is_empty());
            }
        }
        for result in &mut results {
            if context.is_cancelled() && result.is_none() {
                *result = Some(vec![cancelled()]);
            }
            if let Some(evidence) = result {
                for item in evidence {
                    item.elapsed_ms =
                        u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                }
            }
        }
        results
    }
}

#[cfg(test)]
mod tests;
