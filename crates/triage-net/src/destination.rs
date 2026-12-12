//! 分类查询和网络自检共用的来源连接边界。

use std::{io, net::IpAddr};

use reqwest::{Url, dns};

use crate::client::FetchError;

// 连接许可独立于来源端点描述，新端点不会自动获得连接资格。
const SOURCE_HOSTS: &[(&str, &[&str])] = &[
    ("minekuai", &["api.minekuai.cn"]),
    ("modrinth", &["api.modrinth.com", "mod.mcimirror.top"]),
    ("mcmod", &["www.mcmod.cn", "search.mcmod.cn"]),
    ("curseforge", &["www.curseforge.com"]),
    ("curseforge-fingerprint", &["api.curseforge.com"]),
];

fn source_hosts(site: &str) -> &'static [&'static str] {
    SOURCE_HOSTS
        .iter()
        .find_map(|&(id, hosts)| (id == site).then_some(hosts))
        .unwrap_or_default()
}

#[derive(Clone, Copy)]
pub(crate) enum DestinationPolicy {
    Sources,
    #[cfg(any(test, feature = "test-support"))]
    LoopbackFixture,
}

impl DestinationPolicy {
    pub(crate) fn parse(self, site: &str, raw_url: &str) -> Result<Url, FetchError> {
        let url = Url::parse(raw_url).map_err(|_| FetchError::Destination("无效的请求地址"))?;
        self.validate(site, &url)?;
        Ok(url)
    }

    pub(crate) fn redirect(
        self,
        site: &str,
        from: &Url,
        location: &str,
    ) -> Result<Url, FetchError> {
        let next = from
            .join(location)
            .map_err(|_| FetchError::Destination("无效的跳转地址"))?;
        self.validate(site, &next)?;
        if matches!(self, Self::Sources)
            && site == "modrinth"
            && from.host_str() == Some("api.modrinth.com")
            && next.host_str() != from.host_str()
        {
            return Err(FetchError::Destination(
                "Modrinth 官方复核只接受官方同源跳转",
            ));
        }
        #[cfg(any(test, feature = "test-support"))]
        if matches!(self, Self::LoopbackFixture) && from.origin() != next.origin() {
            return Err(FetchError::Destination("本机测试只允许同源跳转"));
        }
        Ok(next)
    }

    fn validate(self, site: &str, url: &Url) -> Result<(), FetchError> {
        if !url.username().is_empty() || url.password().is_some() {
            return Err(FetchError::Destination("来源地址不能携带凭据"));
        }
        match self {
            Self::Sources
                if url.scheme() == "https"
                    && url.port_or_known_default() == Some(443)
                    && url
                        .host_str()
                        .is_some_and(|host| source_hosts(site).contains(&host)) =>
            {
                Ok(())
            }
            #[cfg(any(test, feature = "test-support"))]
            Self::LoopbackFixture
                if url.scheme() == "http" && url.host_str() == Some("127.0.0.1") =>
            {
                Ok(())
            }
            _ => Err(FetchError::Destination(
                "仅允许访问当前来源的受信 HTTPS 地址",
            )),
        }
    }
}

/// 仅静态检查传输层的生产目标许可，不发请求、不解析 DNS。
#[cfg(feature = "test-support")]
pub fn validate_source_destination(site: &str, url: &str) -> Result<(), FetchError> {
    DestinationPolicy::Sources.parse(site, url).map(|_| ())
}

/// 连接器直接使用此处返回的候选地址，不会在检查后再解析来源域名。
/// 用户设置的代理是单独的信任边界；不限制代理自身的地址，也不代替代理的远程 DNS。
pub(crate) struct VerifiedDns;

impl dns::Resolve for VerifiedDns {
    fn resolve(&self, name: dns::Name) -> dns::Resolving {
        Box::pin(async move {
            let host = name.as_str();
            let is_source = SOURCE_HOSTS.iter().any(|(_, hosts)| hosts.contains(&host));
            let addresses: Vec<_> = tokio::net::lookup_host((host, 0))
                .await?
                .filter(|address| !is_source || public_address(address.ip()))
                .collect();
            if addresses.is_empty() {
                return Err(io::Error::other("来源未解析到可用公网地址").into());
            }
            Ok(Box::new(addresses.into_iter()) as dns::Addrs)
        })
    }
}

fn public_address(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !ip.is_private()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_documentation()
                && !matches!(
                    (a, b, c),
                    (0 | 224..=255, _, _)
                        | (100, 64..=127, _)
                        | (192, 0, 0)
                        | (192, 88, 99)
                        | (198, 18..=19, _)
                )
        }
        IpAddr::V6(ip) => {
            if let Some(mapped) = ip.to_ipv4_mapped() {
                return public_address(IpAddr::V4(mapped));
            }
            let [a, b, ..] = ip.segments();
            (0x2000..=0x3fff).contains(&a)
                && !matches!(
                    (a, b),
                    (0x2001, 0..=0x1ff | 0x0db8) | (0x2002, _) | (0x3fff, 0..=0x0fff)
                )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 官方与同来源镜像允许正常跳转() {
        let policy = DestinationPolicy::Sources;
        let search = policy
            .parse("mcmod", "https://search.mcmod.cn/s?key=jei")
            .unwrap();
        assert_eq!(
            policy
                .redirect("mcmod", &search, "/s?key=jade")
                .unwrap()
                .host_str(),
            Some("search.mcmod.cn")
        );
        assert!(
            policy
                .redirect("mcmod", &search, "https://www.mcmod.cn/class/1.html")
                .is_ok()
        );
        assert!(
            policy
                .parse("minekuai", "https://api.minekuai.cn/panel/public/mc-mods")
                .is_ok()
        );
        assert!(
            policy
                .parse("modrinth", "https://mod.mcimirror.top/modrinth/v2/search")
                .is_ok()
        );
        assert!(
            policy
                .parse("modrinth", "https://api.modrinth.com/v2/search")
                .is_ok()
        );
        assert!(
            policy
                .parse("curseforge", "https://www.curseforge.com/minecraft/search")
                .is_ok()
        );
    }

    #[test]
    fn 无关来源和非受信协议不进入传输层() {
        let policy = DestinationPolicy::Sources;
        let start = policy.parse("mcmod", "https://search.mcmod.cn/s").unwrap();
        assert!(
            policy
                .redirect("mcmod", &start, "https://www.curseforge.com/")
                .is_err()
        );
        assert!(
            policy
                .parse("mcmod", "http://www.mcmod.cn/class/1.html")
                .is_err()
        );
        assert!(policy.parse("", "https://www.mcmod.cn/").is_err());
        assert!(policy.parse("mcmod", "https://www.mcmod.cn:8443/").is_err());
    }

    #[test]
    fn 官方指纹与网页白名单互不借用() {
        let policy = DestinationPolicy::Sources;
        let api = "https://api.curseforge.com/v1/fingerprints/432";
        assert!(policy.parse("curseforge-fingerprint", api).is_ok());
        assert!(policy.parse("curseforge", api).is_err());
        for target in [
            "https://www.curseforge.com/",
            "https://mod.mcimirror.top/",
            "https://mediafilez.forgecdn.net/",
            "https://api.curseforge.com:8443/",
            "http://api.curseforge.com/",
            "http://127.0.0.1/",
        ] {
            assert!(policy.parse("curseforge-fingerprint", target).is_err());
        }
    }

    #[test]
    fn modrinth官方复核保留官方同源且不转交镜像() {
        let policy = DestinationPolicy::Sources;
        let official = policy
            .parse("modrinth", "https://api.modrinth.com/v2/search")
            .unwrap();
        assert!(
            policy
                .redirect("modrinth", &official, "/v2/project/jade")
                .is_ok()
        );
        assert!(
            policy
                .redirect(
                    "modrinth",
                    &official,
                    "https://mod.mcimirror.top/modrinth/v2/search"
                )
                .is_err()
        );
    }

    #[test]
    fn 直连只使用公网地址候选() {
        for addr in ["1.1.1.1", "2606:4700::1111"] {
            assert!(public_address(addr.parse().unwrap()));
        }
        for addr in ["192.168.1.1", "100.64.0.1", "::1", "fe80::1", "fd00::1"] {
            assert!(!public_address(addr.parse().unwrap()));
        }
    }
}
