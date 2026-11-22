//! 联网冒烟验证：只读取指定文件，打印 Modrinth 文件级识别证据。
//! 用法：cargo run -p triage-sources --example 验证modrinth -- 文件路径 加载器

use triage_core::{Loader, ModProfile, SideRequirement, Verdict};
use triage_net::{Cache, HttpClient, SiteLimiter, ThrottleConfig};
use triage_sources::{ModrinthSource, RemoteSource};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or("请提供待核查的模组文件路径")?;
    let loader = match args.next().as_deref() {
        Some("fabric") => Loader::Fabric,
        Some("quilt") => Loader::Quilt,
        Some("forge") => Loader::Forge,
        Some("neoforge") => Loader::NeoForge,
        _ => return Err("加载器必须为 fabric、quilt、forge 或 neoforge".into()),
    };
    let file_size = std::fs::metadata(&path)?.len();
    let file_name = std::path::Path::new(&path)
        .file_name()
        .ok_or("文件名无效")?
        .to_string_lossy()
        .into_owned();
    let profile = ModProfile {
        id: "联网核查".into(),
        file_name,
        file_path: path,
        file_size,
        file_sha256: None,
        loader,
        metadata_origin: None,
        descriptor_read: false,
        warnings: Vec::new(),
        mod_id: String::new(),
        display_name: String::new(),
        description: String::new(),
        version: String::new(),
        declared_environment: None,
        entrypoints: Vec::new(),
        dependency_sides: Vec::new(),
        depends_on: Vec::new(),
        dependency_details: Vec::new(),
        bundled_mods: Vec::new(),
        provides: Vec::new(),
        nested_jars: 0,
        readable: true,
        read_error: None,
        overridden: false,
        verdict: Verdict {
            requirement: SideRequirement::Unresolved,
            supporting: Vec::new(),
            dissenting: Vec::new(),
            inconclusive: Vec::new(),
        },
    };
    let http = HttpClient::new(
        SiteLimiter::new(ThrottleConfig::api()),
        Cache::with_default_ttl(),
    )?;
    let evidence = ModrinthSource::default().probe(&profile, &http).await;
    println!("{}", serde_json::to_string_pretty(&evidence)?);
    if evidence
        .iter()
        .any(|item| item.supports.is_some() && item.rationale.contains("SHA-512"))
    {
        println!("文件级联网核查通过");
        Ok(())
    } else {
        Err("未取得经哈希核实的侧别证据，请检查上方来源详情".into())
    }
}
