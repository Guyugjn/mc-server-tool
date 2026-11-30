//! 版本判断的保守子集。带限定符、复杂 Quilt 结构等交还加载器核对。

use crate::dependency::{VersionDialect, VersionRequirement};
use std::cmp::Ordering;

/// 三态版本核对，未知绝不等于不满足。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionMatch {
    /// 已能确定满足。
    Satisfied,
    /// 已能确定不满足。
    Unsatisfied,
    /// 语法或版本超出当前可证明的子集。
    Unknown,
}

/// 按原生语法核对版本；没有把 Maven 或 Quilt 当作通用 SemVer。
#[must_use]
pub fn check_version(
    requirement: &VersionRequirement,
    dialect: VersionDialect,
    version: &str,
) -> VersionMatch {
    match requirement {
        VersionRequirement::Any => VersionMatch::Satisfied,
        VersionRequirement::Unknown(_) => VersionMatch::Unknown,
        VersionRequirement::All(parts) => {
            combine(parts.iter().map(|s| expression(s, dialect, version)), false)
        }
        VersionRequirement::AnyOf(parts) => {
            combine(parts.iter().map(|s| expression(s, dialect, version)), true)
        }
    }
}

fn combine(values: impl Iterator<Item = VersionMatch>, any: bool) -> VersionMatch {
    let mut unknown = false;
    let mut seen = false;
    let mut unsatisfied = false;
    for value in values {
        seen = true;
        if any && value == VersionMatch::Satisfied {
            return value;
        }
        unsatisfied |= value == VersionMatch::Unsatisfied;
        unknown |= value == VersionMatch::Unknown;
    }
    if !seen || unknown {
        VersionMatch::Unknown
    } else if any || unsatisfied {
        VersionMatch::Unsatisfied
    } else {
        VersionMatch::Satisfied
    }
}

fn expression(raw: &str, dialect: VersionDialect, version: &str) -> VersionMatch {
    if raw.len() > 4096 || version.len() > 256 {
        return VersionMatch::Unknown;
    }
    let raw = raw.trim();
    match dialect {
        VersionDialect::Fabric => combine(
            raw.split_whitespace()
                .map(|part| fabric_predicate(part, version)),
            false,
        ),
        VersionDialect::Maven => maven(raw, version),
        // Quilt 的嵌套 any/all/unless 与 Fabric 谓词不是同一种语法。
        VersionDialect::Quilt | VersionDialect::Unknown => VersionMatch::Unknown,
    }
}

fn numeric(raw: &str) -> Option<Vec<u64>> {
    if raw.is_empty() || raw.len() > 256 {
        return None;
    }
    let mut numbers = Vec::new();
    for piece in raw.split('.') {
        if numbers.len() >= 16
            || piece.is_empty()
            || !piece.bytes().all(|b| b.is_ascii_digit())
            || (piece.len() > 1 && piece.starts_with('0'))
        {
            return None;
        }
        numbers.push(piece.parse().ok()?);
    }
    Some(numbers)
}

fn compare(left: &[u64], right: &[u64]) -> Ordering {
    for index in 0..left.len().max(right.len()) {
        let order = left
            .get(index)
            .copied()
            .unwrap_or(0)
            .cmp(&right.get(index).copied().unwrap_or(0));
        if order != Ordering::Equal {
            return order;
        }
    }
    Ordering::Equal
}

fn matched(value: bool) -> VersionMatch {
    if value {
        VersionMatch::Satisfied
    } else {
        VersionMatch::Unsatisfied
    }
}

fn fabric_predicate(raw: &str, version: &str) -> VersionMatch {
    if raw == "*" {
        return VersionMatch::Satisfied;
    }
    let (op, operand) = [">=", "<=", ">", "<", "=", "~", "^"]
        .into_iter()
        .find_map(|op| raw.strip_prefix(op).map(|rest| (op, rest)))
        .unwrap_or(("=", raw));
    let Some(current) = numeric(version) else {
        return VersionMatch::Unknown;
    };
    let pieces: Vec<_> = operand.split('.').collect();
    if let Some(wildcard) = pieces.iter().position(|p| matches!(*p, "*" | "x" | "X")) {
        if op != "="
            || !pieces
                .iter()
                .skip(wildcard)
                .all(|p| matches!(*p, "*" | "x" | "X"))
        {
            return VersionMatch::Unknown;
        }
        if wildcard == 0 {
            return VersionMatch::Satisfied;
        }
        let Some(prefix) = numeric(
            &pieces
                .iter()
                .take(wildcard)
                .copied()
                .collect::<Vec<_>>()
                .join("."),
        ) else {
            return VersionMatch::Unknown;
        };
        return matched(
            prefix
                .iter()
                .enumerate()
                .all(|(i, n)| current.get(i).copied().unwrap_or(0) == *n),
        );
    }
    let Some(target) = numeric(operand) else {
        return VersionMatch::Unknown;
    };
    let ordering = compare(&current, &target);
    match op {
        "=" => matched(ordering == Ordering::Equal),
        ">=" => matched(ordering != Ordering::Less),
        "<=" => matched(ordering != Ordering::Greater),
        ">" => matched(ordering == Ordering::Greater),
        "<" => matched(ordering == Ordering::Less),
        "^" | "~" => {
            // 只解释完整三段数字，短版本、预发行和任意限定符保持未知。
            if target.len() != 3 || current.len() != 3 {
                return VersionMatch::Unknown;
            }
            // caret 的兼容范围按「首个非零位」截断：^1.2.3 兼容 1.x，
            // ^0.2.3 兼容 0.2.x，^0.0.1 只兼容 0.0.1。只比较主版本会把
            // 0.x 的不兼容升级误判为满足，而预检的错误方向必须保守。
            let shared = if op == "~" {
                2
            } else if target[0] > 0 {
                1
            } else if target[1] > 0 {
                2
            } else {
                3
            };
            matched(ordering != Ordering::Less && current[..shared] == target[..shared])
        }
        _ => VersionMatch::Unknown,
    }
}

fn maven(raw: &str, version: &str) -> VersionMatch {
    let Some(current) = numeric(version) else {
        return VersionMatch::Unknown;
    };
    // 单独裸版本是 Maven 推荐版本，不当作严格等值约束。
    let Some(open) = raw.chars().next().filter(|c| matches!(c, '[' | '(')) else {
        return VersionMatch::Unknown;
    };
    let Some(close) = raw.chars().last().filter(|c| matches!(c, ']' | ')')) else {
        return VersionMatch::Unknown;
    };
    let Some(inner) = raw.get(1..raw.len().saturating_sub(1)) else {
        return VersionMatch::Unknown;
    };
    if let Some((lower, upper)) = inner.split_once(',') {
        if upper.contains(',')
            || lower.trim().is_empty() && (upper.trim().is_empty() || open != '(')
            || upper.trim().is_empty() && close != ')'
        {
            return VersionMatch::Unknown;
        }
        if let (Some(low), Some(high)) = (numeric(lower.trim()), numeric(upper.trim()))
            && compare(&low, &high) == Ordering::Greater
        {
            return VersionMatch::Unknown;
        }
        let lower_match = if lower.trim().is_empty() {
            VersionMatch::Satisfied
        } else if let Some(bound) = numeric(lower.trim()) {
            let order = compare(&current, &bound);
            matched(order == Ordering::Greater || open == '[' && order == Ordering::Equal)
        } else {
            VersionMatch::Unknown
        };
        let upper_match = if upper.trim().is_empty() {
            VersionMatch::Satisfied
        } else if let Some(bound) = numeric(upper.trim()) {
            let order = compare(&current, &bound);
            matched(order == Ordering::Less || close == ']' && order == Ordering::Equal)
        } else {
            VersionMatch::Unknown
        };
        // 非法/未知的半边不能被另一半的不满足掩盖成确定错误。
        if lower_match == VersionMatch::Unknown || upper_match == VersionMatch::Unknown {
            VersionMatch::Unknown
        } else {
            combine([lower_match, upper_match].into_iter(), false)
        }
    } else if open == '[' && close == ']' {
        numeric(inner.trim()).map_or(VersionMatch::Unknown, |target| {
            matched(compare(&current, &target) == Ordering::Equal)
        })
    } else {
        VersionMatch::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn check(raw: &str, dialect: VersionDialect, version: &str) -> VersionMatch {
        check_version(&VersionRequirement::All(vec![raw.into()]), dialect, version)
    }
    #[test]
    fn fabric比较与通配及完整三段范围() {
        for (raw, version, expected) in [
            (">=1.2 <2", "1.5.0", VersionMatch::Satisfied),
            (">=1.2 <2", "2.0", VersionMatch::Unsatisfied),
            ("1.2.x", "1.3", VersionMatch::Unsatisfied),
            ("^0.2.3", "0.3.0", VersionMatch::Unsatisfied),
            ("^0.2.3", "0.2.2", VersionMatch::Unsatisfied),
            ("^0.2.3", "0.2.9", VersionMatch::Satisfied),
            ("^0.2.3", "1.0.0", VersionMatch::Unsatisfied),
            ("^0.0.1", "0.9.0", VersionMatch::Unsatisfied),
            ("^0.0.1", "0.0.1", VersionMatch::Satisfied),
            ("^0.0.1", "0.0.2", VersionMatch::Unsatisfied),
            (
                "^18446744073709551615.0.0",
                "18446744073709551615.1.0",
                VersionMatch::Satisfied,
            ),
            ("~1.2.3", "1.2.9", VersionMatch::Satisfied),
            ("~1.2.3", "1.3.0", VersionMatch::Unsatisfied),
        ] {
            assert_eq!(check(raw, VersionDialect::Fabric, version), expected);
        }
    }
    #[test]
    fn maven区间端点不可混同semver() {
        assert_eq!(
            check("[1.0,2.0)", VersionDialect::Maven, "2.0"),
            VersionMatch::Unsatisfied
        );
        assert_eq!(
            check("(,2.0]", VersionDialect::Maven, "2"),
            VersionMatch::Satisfied
        );
        assert_eq!(
            check("[1.0]", VersionDialect::Maven, "1"),
            VersionMatch::Satisfied
        );
        for raw in [
            "1.0",
            ">=1.0",
            "[1,2],[3,4]",
            "[1-beta,2)",
            "[x,0)",
            "[3,1)",
            "[,2]",
            "[1,]",
        ] {
            assert_eq!(
                check(raw, VersionDialect::Maven, "1"),
                VersionMatch::Unknown
            );
        }
    }
    #[test]
    fn 未知限定符和quilt保持核对且不溢出() {
        for raw in [
            "^1",
            ">=1-beta",
            "^18446744073709551616.0.0",
            ">=9999999999999999999999999",
            "中文",
            "||",
        ] {
            assert_eq!(
                check(raw, VersionDialect::Fabric, "1.2.3"),
                VersionMatch::Unknown
            );
        }
        assert_eq!(
            check(">=1", VersionDialect::Quilt, "0"),
            VersionMatch::Unknown
        );
        assert_eq!(
            check(">=1", VersionDialect::Fabric, "${file.jarVersion}"),
            VersionMatch::Unknown
        );
    }
    #[test]
    fn fabric数组是或而不是且() {
        let requirement = VersionRequirement::AnyOf(vec!["1.x".into(), "3.x".into()]);
        assert_eq!(
            check_version(&requirement, VersionDialect::Fabric, "3.1"),
            VersionMatch::Satisfied
        );
        assert_eq!(
            check_version(&requirement, VersionDialect::Fabric, "2.0"),
            VersionMatch::Unsatisfied
        );
    }
}
