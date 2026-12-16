//! 学科、职位与权限模型。
//!
//! 这份定义是服务端与前端共享的"唯一真相"：前端 `common.js` 的等级判断、
//! 后端的名额统计都指向这里。改一处必须同步另一处。

use once_cell::sync::Lazy;

/// 学科列表（顺序即前端展示顺序）
pub const SUBJECTS: [&str; 12] = [
    "语文", "数学", "英语", "物理", "化学", "生物", "地理", "政治", "历史", "艺术", "信息",
    "心理",
];

/// 一个职位的定义
#[derive(Debug, Clone, Copy)]
pub struct PositionDef {
    /// 名额上限。`None` = 不限名额
    pub limit: Option<i64>,
    /// 角色等级：0 普通 / 1 管理员 / 2 超管
    pub level: i64,
    /// 专项权限点（与等级无关）
    pub perms: &'static [&'static str],
}

/// 职位表
pub static POSITIONS: Lazy<std::collections::HashMap<String, PositionDef>> =
    Lazy::new(|| {
        let mut m = std::collections::HashMap::new();
        m.insert(
            "班主任".to_string(),
            PositionDef {
                limit: Some(1),
                level: 2,
                perms: &[],
            },
        );
        m.insert(
            "班长".to_string(),
            PositionDef {
                limit: Some(2),
                level: 1,
                perms: &[],
            },
        );
        m.insert(
            "团支书".to_string(),
            PositionDef {
                limit: Some(1),
                level: 1,
                perms: &[],
            },
        );
        m.insert(
            "电教委员".to_string(),
            PositionDef {
                limit: Some(1),
                level: 2,
                perms: &[],
            },
        );
        m.insert(
            "学习委员".to_string(),
            PositionDef {
                limit: Some(1),
                level: 1,
                perms: &[],
            },
        );
        m.insert(
            "劳动委员".to_string(),
            PositionDef {
                limit: Some(1),
                level: 0,
                perms: &["duty"],
            },
        );
        m.insert(
            "生活委员".to_string(),
            PositionDef {
                limit: Some(1),
                level: 1,
                perms: &[],
            },
        );
        for s in SUBJECTS {
            m.insert(
                format!("{s}课代表"),
                PositionDef {
                    limit: Some(3),
                    level: 1,
                    perms: &[],
                },
            );
        }
        m.insert(
            "我不是以上职位".to_string(),
            PositionDef {
                limit: None,
                level: 0,
                perms: &[],
            },
        );
        m
    });

/// 职位展示顺序
pub fn position_order() -> Vec<String> {
    let mut v: Vec<String> = vec![
        "班主任".into(),
        "班长".into(),
        "团支书".into(),
        "电教委员".into(),
        "学习委员".into(),
        "劳动委员".into(),
        "生活委员".into(),
    ];
    v.extend(SUBJECTS.iter().map(|s| format!("{s}课代表")));
    v.push("我不是以上职位".into());
    v
}

/// 允许在后台调整名额的职位（"我不是以上职位"不限名额，不在其中）
pub fn configurable_positions() -> Vec<String> {
    position_order()
        .into_iter()
        .filter(|p| {
            POSITIONS
                .get(p.as_str())
                .map(|d| d.limit.is_some())
                .unwrap_or(false)
        })
        .collect()
}

/// 职位定义
pub fn position_def(name: &str) -> Option<&'static PositionDef> {
    POSITIONS.get(name)
}
/// 职位是否存在（后台设置职位时校验）
pub fn is_valid_position(name: &str) -> bool {
    POSITIONS.contains_key(name)
}

/// 等级：主职位与第二职位取**较高**的那个
pub fn level_of_positions(position: Option<&str>, position2: Option<&str>) -> i64 {
    let lvl = |p: Option<&str>| -> i64 {
        p.and_then(|n| POSITIONS.get(n)).map(|d| d.level).unwrap_or(0)
    };
    lvl(position).max(lvl(position2))
}

/// 专项权限点登记表（名称 + 中文标签）。
///
/// 路由用 `RequirePermOf<MIN, P>` 声明「等级达标 **或** 持有该权限点」，
/// 班级自治时就能把某一项小职责单独授权给课代表 / 委员，而不必把人提成管理员。
/// 新增权限点只需要在这里登记 + 写一个 `PermName` 空类型。
pub const PERMISSION_POINTS: &[(&str, &str)] = &[
    ("duty", "值日表管理"),
    ("manage_notices", "公告发布"),
    ("manage_schedule", "课表维护"),
    ("manage_client_settings", "客户端下载配置"),
];

/// 是否是登记在册的权限点
pub fn is_known_perm(name: &str) -> bool {
    PERMISSION_POINTS.iter().any(|(n, _)| *n == name)
}

/// 权限点中文标签（后台展示 / 错误文案用）
pub fn perm_label(name: &str) -> &'static str {
    PERMISSION_POINTS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, l)| *l)
        .unwrap_or("该权限")
}

/// 归一化权限点列表：白名单过滤 + 去重（未知权限点一律丢弃，
/// 避免后台接口被塞进任意字符串后一路带到权限判定里）。
pub fn normalize_perms(raw: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in raw {
        let p = p.trim();
        if p.is_empty() || !is_known_perm(p) || out.iter().any(|x| x == p) {
            continue;
        }
        out.push(p.to_string());
    }
    out
}

/// 专项权限点：主职位与第二职位的 `perms` 取**并集**
pub fn perms_of_positions(position: Option<&str>, position2: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    for p in [position, position2].into_iter().flatten() {
        if let Some(def) = POSITIONS.get(p) {
            for perm in def.perms {
                if !out.iter().any(|x| x == perm) {
                    out.push(perm.to_string());
                }
            }
        }
    }
    out
}

/// 名额下限 / 上限（后台改名额时的边界）
pub const POSITION_LIMIT_MIN: i64 = 1;
pub const POSITION_LIMIT_MAX: i64 = 999;

/// 默认名额
pub fn default_limit(name: &str) -> Option<i64> {
    POSITIONS.get(name).and_then(|d| d.limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subject_list_is_stable() {
        assert_eq!(SUBJECTS.len(), 12);
        assert_eq!(SUBJECTS[0], "语文");
        assert_eq!(SUBJECTS[11], "心理");
    }

    #[test]
    fn levels_use_max_of_two_positions() {
        // 班主任=2 与 普通=0 → 2
        assert_eq!(level_of_positions(Some("班主任"), Some("劳动委员")), 2);
        // 劳动委员是 0 级但带 duty 权限点
        assert_eq!(level_of_positions(Some("劳动委员"), None), 0);
        assert_eq!(perms_of_positions(Some("劳动委员"), None), vec!["duty"]);
    }

    #[test]
    fn unlimited_position_is_not_configurable() {
        assert!(!configurable_positions().contains(&"我不是以上职位".to_string()));
        assert!(configurable_positions().contains(&"劳动委员".to_string()));
    }

    #[test]
    fn perm_registry_filters_unknown_and_dedupes() {
        assert!(is_known_perm("duty"));
        assert!(is_known_perm("manage_schedule"));
        assert!(!is_known_perm("root"));
        assert_eq!(perm_label("manage_notices"), "公告发布");
        assert_eq!(perm_label("nope"), "该权限");

        let raw = vec![
            "duty".to_string(),
            " duty ".to_string(),
            "root".to_string(),
            "".to_string(),
            "manage_schedule".to_string(),
        ];
        assert_eq!(
            normalize_perms(&raw),
            vec!["duty".to_string(), "manage_schedule".to_string()]
        );
    }
}
