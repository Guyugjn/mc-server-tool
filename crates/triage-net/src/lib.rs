//! 远程访问的基础设施：限流、缓存、统一的客户端封装。
//!
//! 设计要点是把「怎么访问」和「访问什么」分开。数据源只描述自己需要
//! 哪个 URL，限流与缓存由这一层统一处理——这样加新数据源不必重复
//! 实现节流逻辑，也不会因为某个来源忘了限流而把整个程序拖坏。
//!
//! 两层限流并存，各有各的保护对象（详见 [`throttle`] 模块头）：
//! [`SiteLimiter`] 保护对方站点，[`InflightLimiter`] 保护本机。

pub mod cache;
pub mod client;
mod destination;
mod response_policy;
pub mod throttle;

pub use cache::{Cache, CacheClearReport, CacheKey};
pub use client::{FetchOutcome, HttpClient, rate_limit_reason};
#[cfg(feature = "test-support")]
pub use destination::validate_source_destination;
pub use response_policy::looks_like_mcmod_soft_limit;
pub use throttle::{
    DEFAULT_MAX_INFLIGHT, InflightLimiter, InflightPermit, Permit, SiteLimiter, ThrottleConfig,
};
