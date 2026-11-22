use std::sync::Arc;
use triage_config::BUILTIN_CLIENT_LIST_SOURCE_ID;
use triage_core::Confidence;
use triage_sources::{CurseForgeSource, McModSource, MinekuaiSource, ModrinthSource, RemoteSource};

pub(crate) struct SourceDefinition {
    pub id: &'static str,
    pub label: &'static str,
    pub note: &'static str,
    pub proxy_may_be_needed: bool,
    pub may_require_verification: bool,
    pub verdict_priority: Confidence,
    factory: Option<fn() -> Arc<dyn RemoteSource>>,
}

impl SourceDefinition {
    pub(crate) fn is_local(&self) -> bool {
        self.factory.is_none()
    }
}

pub(crate) const SOURCES: &[SourceDefinition] = &[
    SourceDefinition {
        id: "minekuai",
        label: "麦块",
        note: "使用公开接口，支持中文标题与描述。",
        proxy_may_be_needed: false,
        may_require_verification: false,
        verdict_priority: Confidence::Curated,
        factory: Some(|| Arc::new(MinekuaiSource)),
    },
    SourceDefinition {
        id: "modrinth",
        label: "Modrinth",
        note: "优先按文件摘要精确识别，并保留官方查询回退。",
        proxy_may_be_needed: false,
        may_require_verification: false,
        verdict_priority: Confidence::Verified,
        factory: Some(|| Arc::new(ModrinthSource::default())),
    },
    SourceDefinition {
        id: "mcmod",
        label: "MC百科",
        note: "参考项目的运行环境。站点可能要求人工验证。",
        proxy_may_be_needed: false,
        may_require_verification: true,
        verdict_priority: Confidence::Verified,
        factory: Some(|| Arc::new(McModSource)),
    },
    SourceDefinition {
        id: "curseforge",
        label: "CurseForge",
        note: "网页核查无需密钥；另行授权后可用官方指纹核对文件身份。两者均不判定侧别。",
        proxy_may_be_needed: true,
        may_require_verification: true,
        verdict_priority: Confidence::Hint,
        factory: Some(|| Arc::new(CurseForgeSource)),
    },
    SourceDefinition {
        id: BUILTIN_CLIENT_LIST_SOURCE_ID,
        label: "内置客户端名单",
        note: "不联网。实际读取到的模组 ID 或别名精确命中才参与裁决；名称匹配和个人学习只作提示。",
        proxy_may_be_needed: false,
        may_require_verification: false,
        verdict_priority: Confidence::Curated,
        factory: None,
    },
];

pub(crate) fn make_source(id: &str) -> Option<Arc<dyn RemoteSource>> {
    let source = SOURCES.iter().find(|source| source.id == id)?;
    source.factory.map(|factory| factory())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn 目录工厂与配置出厂来源相符() {
        let defaults = triage_config::Config::default();
        let known: BTreeSet<_> = SOURCES.iter().map(|source| source.id).collect();
        let configured: BTreeSet<_> = defaults
            .sources
            .iter()
            .map(|source| source.id.as_str())
            .collect();
        assert_eq!(known.len(), SOURCES.len());
        assert_eq!(known, configured);
        for source in SOURCES {
            if source.id == BUILTIN_CLIENT_LIST_SOURCE_ID {
                assert!(source.is_local());
                assert!(make_source(source.id).is_none());
            } else {
                assert!(!source.is_local());
                assert_eq!(
                    make_source(source.id).expect("远程来源可构造").id(),
                    source.id
                );
            }
        }
        assert!(make_source("未登记").is_none());
    }
}
