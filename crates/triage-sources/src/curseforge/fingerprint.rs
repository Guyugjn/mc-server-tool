//! 官方指纹仅用于检索：再核对完整文件的长度与官方 SHA-1，避免 32 位碰撞串项。

use super::SITE;
use crate::{ProbeContext, inconclusive, inconclusive_kind};
use serde::Deserialize;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{Read, Seek};
use triage_core::{
    Evidence, EvidenceKind, ModProfile,
    fingerprint::{CurseForgeFingerprint, curseforge_significant},
};
use triage_net::{FetchOutcome, HttpClient};

#[cfg(test)]
mod tests;

const MAX_BYTES: u64 = 128 * 1024 * 1024;
const BLOCK_BYTES: usize = 64 * 1024;
const BUFFERED_BYTES: usize = 1024 * 1024;
const BATCH: usize = 64;
const LABEL: &str = "CurseForge";
const CANCELLED: &str = "扫描已取消，未查询官方指纹";
const READ_ERROR: &str = "无法读取文件，未查询官方指纹";
const GREW: &str = "扫描文件读取时变长，未查询官方指纹";
const SHRANK: &str = "扫描文件读取时变短，未查询官方指纹";
// 每个阻塞批次只复用一份缓冲区；全进程最多 4 MiB 小文件缓存。
static BUFFER_SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

#[derive(Debug)]
struct Identity {
    fingerprint: u32,
    length: u64,
    sha1: String,
}

struct ReadBuffers<'a> {
    slots: &'a tokio::sync::Semaphore,
    streaming: Vec<u8>,
    buffered: Option<(Vec<u8>, tokio::sync::SemaphorePermit<'a>)>,
}

impl<'a> ReadBuffers<'a> {
    fn new(slots: &'a tokio::sync::Semaphore) -> Self {
        Self {
            slots,
            streaming: Vec::new(),
            buffered: None,
        }
    }

    fn small(&mut self, len: usize) -> Option<&mut [u8]> {
        if self.buffered.is_none() {
            let permit = self.slots.try_acquire().ok()?;
            let mut bytes = Vec::new();
            bytes.try_reserve_exact(BUFFERED_BYTES).ok()?;
            self.buffered = Some((bytes, permit));
        }
        let (bytes, _) = self.buffered.as_mut()?;
        bytes.resize(bytes.len().max(len), 0);
        Some(&mut bytes[..len])
    }
}

fn read_identity(
    profile: &ModProfile,
    ctx: &ProbeContext,
    buffers: &mut ReadBuffers<'_>,
) -> Result<Identity, &'static str> {
    if ctx.is_cancelled() {
        return Err(CANCELLED);
    }
    let expected = profile
        .file_sha256
        .as_deref()
        .ok_or("缺少扫描文件摘要，未查询官方指纹")?;
    if profile.file_size > MAX_BYTES {
        return Err("文件超过 128 MiB 指纹读取上限，未查询官方指纹");
    }
    let path = &profile.file_path;
    let meta = std::fs::symlink_metadata(path).map_err(|_| "无法检查文件，未查询官方指纹")?;
    if !meta.is_file() || meta.len() != profile.file_size {
        return Err("扫描文件身份已变化，未查询官方指纹");
    }
    let mut file = File::open(path).map_err(|_| "无法打开文件，未查询官方指纹")?;
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() == profile.file_size)
    {
        return Err("扫描文件身份已变化，未查询官方指纹");
    }
    read_content(&mut file, profile.file_size, expected, buffers, || {
        ctx.is_cancelled()
    })
}

fn read_content(
    file: &mut (impl Read + Seek),
    size: u64,
    expected: &str,
    buffers: &mut ReadBuffers<'_>,
    cancelled: impl Fn() -> bool,
) -> Result<Identity, &'static str> {
    let mut count = 0;
    let mut sha1 = Sha1::new();
    let mut sha256 = Sha256::new();
    let mut fingerprint;
    if size <= BUFFERED_BYTES as u64
        && let Some(bytes) = buffers.small(size as usize)
    {
        // 三种摘要和过滤长度使用同一份已读取的原始字节。
        for chunk in bytes.chunks_mut(BLOCK_BYTES) {
            let mut rest = &mut *chunk;
            while !rest.is_empty() {
                let n = read_block(file, rest, &cancelled)?;
                if n == 0 {
                    return Err(SHRANK);
                }
                rest = &mut rest[n..];
            }
            count += significant_byte_count(chunk);
            sha1.update(&*chunk);
            sha256.update(&*chunk);
        }
        if read_block(file, &mut [0], &cancelled)? != 0 {
            return Err(GREW);
        }
        fingerprint = CurseForgeFingerprint::new(count);
        for chunk in bytes.chunks(BLOCK_BYTES) {
            if cancelled() {
                return Err(CANCELLED);
            }
            fingerprint.update(chunk);
        }
    } else {
        // 大文件或缓冲区用尽时，继续用同一句柄分两遍流式读取。
        buffers.streaming.resize(BLOCK_BYTES, 0);
        let mut stream = |file: &mut _, visit: &mut dyn FnMut(&[u8])| {
            let mut total = 0;
            loop {
                let remaining = (size - total + 1).min(BLOCK_BYTES as u64) as usize;
                let n = read_block(file, &mut buffers.streaming[..remaining], &cancelled)?;
                if n == 0 {
                    break;
                }
                total += n as u64;
                if total > size {
                    return Err(GREW);
                }
                visit(&buffers.streaming[..n]);
            }
            if total != size {
                return Err(SHRANK);
            }
            Ok(())
        };
        stream(file, &mut |bytes| count += significant_byte_count(bytes))?;
        file.rewind()
            .map_err(|_| "无法重新核实文件，未查询官方指纹")?;
        fingerprint = CurseForgeFingerprint::new(count);
        let mut second_count = 0;
        stream(file, &mut |bytes| {
            second_count += significant_byte_count(bytes);
            fingerprint.update(bytes);
            sha1.update(bytes);
            sha256.update(bytes);
        })?;
        if second_count != count {
            return Err("文件内容在指纹读取时发生变化，未查询官方指纹");
        }
    }
    if cancelled() {
        return Err(CANCELLED);
    }
    if !crate::file_identity::hex(sha256.finalize()).eq_ignore_ascii_case(expected) {
        return Err("文件内容与扫描摘要不符，未查询官方指纹");
    }
    Ok(Identity {
        fingerprint: fingerprint.finish(),
        length: size,
        sha1: crate::file_identity::hex(sha1.finalize()),
    })
}

fn significant_byte_count(bytes: &[u8]) -> u32 {
    bytes.iter().filter(|&&b| curseforge_significant(b)).count() as u32
}

fn read_block(
    file: &mut impl Read,
    bytes: &mut [u8],
    cancelled: &impl Fn() -> bool,
) -> Result<usize, &'static str> {
    loop {
        if cancelled() {
            return Err(CANCELLED);
        }
        match file.read(bytes) {
            Ok(n) => return Ok(n),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => (),
            Err(_) => return Err(READ_ERROR),
        }
    }
}

#[derive(Deserialize)]
struct Response {
    data: Matches,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Matches {
    exact_matches: Vec<Project>,
}
#[derive(Deserialize)]
struct Project {
    id: u32,
    file: OfficialFile,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OfficialFile {
    id: u32,
    game_id: u32,
    mod_id: u32,
    file_fingerprint: u32,
    file_length: u64,
    hashes: Vec<FileHash>,
}
#[derive(Deserialize)]
struct FileHash {
    algo: u32,
    value: String,
}

fn match_file(local: &Identity, matches: &Matches) -> Option<Evidence> {
    let mut identities = BTreeSet::new();
    let mut candidate = false;
    for project in &matches.exact_matches {
        let f = &project.file;
        if f.file_fingerprint != local.fingerprint {
            continue;
        }
        candidate = true;
        if f.game_id != 432
            || project.id == 0
            || f.mod_id != project.id
            || f.id == 0
            || f.file_length != local.length
        {
            continue;
        }
        let mut hashes = f.hashes.iter().filter(|h| h.algo == 1).peekable();
        if hashes.peek().is_some() && hashes.all(|h| h.value.eq_ignore_ascii_case(&local.sha1)) {
            identities.insert((f.mod_id, f.id));
        }
    }
    if !candidate {
        return None;
    }
    if identities.len() == 1
        && let Some((project, file)) = identities.first()
    {
        Some(inconclusive(SITE, LABEL, format!("官方文件指纹、长度和 SHA-1 一致：项目 {project}，文件 {file}。文件身份不代表运行侧别。"))
            .with_reference(format!("https://www.curseforge.com/projects/{project}")))
    } else {
        Some(inconclusive(
            SITE,
            LABEL,
            "官方指纹候选的文件摘要、长度或项目身份无法唯一核实，不作为文件身份或侧别证据。",
        ))
    }
}

pub(super) async fn lookup(
    profiles: &[ModProfile],
    http: &HttpClient,
    ctx: &ProbeContext,
) -> Vec<Option<Vec<Evidence>>> {
    let Some(key) = ctx.curseforge_key() else {
        return vec![None; profiles.len()];
    };
    let mut output = vec![None; profiles.len()];
    for (chunk, rows) in profiles.chunks(BATCH).zip(output.chunks_mut(BATCH)) {
        if ctx.curseforge_api_denied() {
            break;
        }
        let profiles = chunk.to_vec();
        let context = ctx.clone();
        let Ok(identities) = tokio::task::spawn_blocking(move || {
            let mut buffers = ReadBuffers::new(&BUFFER_SLOTS);
            profiles
                .iter()
                .map(|p| read_identity(p, &context, &mut buffers))
                .collect::<Vec<_>>()
        })
        .await
        else {
            rows.fill(Some(vec![inconclusive_kind(
                SITE,
                LABEL,
                EvidenceKind::LocalError,
                "指纹读取任务未完成",
            )]));
            continue;
        };
        let mut fingerprints = BTreeSet::new();
        for (result, row) in identities.iter().zip(rows.iter_mut()) {
            match result {
                Ok(id) => {
                    fingerprints.insert(id.fingerprint);
                }
                Err(message) => {
                    *row = Some(vec![inconclusive_kind(
                        SITE,
                        LABEL,
                        EvidenceKind::LocalError,
                        *message,
                    )]);
                }
            }
        }
        if fingerprints.is_empty() || ctx.is_cancelled() || ctx.curseforge_api_denied() {
            continue;
        }
        let fingerprints: Vec<_> = fingerprints.into_iter().collect();
        let response = match http
            .curseforge_fingerprints::<Response>(&fingerprints, key, &ctx.ticket)
            .await
        {
            Ok(FetchOutcome::Ok(data)) => Ok(data.data),
            Ok(FetchOutcome::RateLimited { retry_after }) => Err(inconclusive_kind(
                SITE,
                LABEL,
                EvidenceKind::RateLimited,
                triage_net::rate_limit_reason(retry_after),
            )),
            Err(triage_net::client::FetchError::Status { status: 401 | 403 }) => {
                ctx.deny_curseforge_api();
                // 没有文件身份，当前档案仍可走无需密钥的网页核查。
                break;
            }
            _ => Err(inconclusive_kind(
                SITE,
                LABEL,
                EvidenceKind::NetworkError,
                "官方文件匹配接口不可用或响应无效，未确认文件身份。",
            )),
        };
        for ((identity, row), profile) in identities.into_iter().zip(rows).zip(chunk) {
            if let Ok(id) = identity {
                *row = match &response {
                    Ok(matches) => {
                        if let Some(evidence) = match_file(&id, matches) {
                            Some(vec![evidence])
                        } else {
                            ctx.record_curseforge_miss(profile);
                            None
                        }
                    }
                    Err(evidence) => Some(vec![evidence.clone()]),
                };
            }
        }
    }
    output
}
