use triage_config::{Config, JvmConfig};

#[test]
fn 标准参数清单与最终输出完整一致() {
    let 声明: serde_json::Value =
        serde_json::from_str(include_str!("../../../src/lib/jvm-policy.json")).unwrap();
    assert_eq!(声明, serde_json::json!({ "g1gc_args": ["-XX:+UseG1GC"] }));
    let 配置 = JvmConfig::default();
    assert_eq!(配置.expand(), ["-Xms4G", "-Xmx8G", "-XX:+UseG1GC"]);
    assert_eq!(
        serde_json::to_value(&配置).unwrap(),
        serde_json::json!({
            "xms": "4G",
            "xmx": "8G",
            "use_preset": true,
            "extra_args": []
        })
    );
}

#[test]
fn 输出顺序为堆设置收集器选择用户追加() {
    let 配置 = JvmConfig {
        xms: "512M".into(),
        xmx: "2G".into(),
        use_preset: true,
        extra_args: vec![
            "  -D服务器名称=中文 测试服  ".into(),
            String::new(),
            " \t ".into(),
            " -Xmx3G ".into(),
            "-XX:-UseG1GC".into(),
        ],
    };
    assert_eq!(
        配置.expand(),
        [
            "-Xms512M",
            "-Xmx2G",
            "-XX:+UseG1GC",
            "-D服务器名称=中文 测试服",
            "-Xmx3G",
            "-XX:-UseG1GC",
        ]
    );
}

#[test]
fn 关闭选择保留堆与完整用户参数() {
    let 配置 = JvmConfig {
        xms: "256M".into(),
        xmx: "1G".into(),
        use_preset: false,
        extra_args: vec![" -D消息=欢迎 中文玩家 ".into(), "-XX:+UseSerialGC".into()],
    };
    assert_eq!(
        配置.expand(),
        [
            "-Xms256M",
            "-Xmx1G",
            "-D消息=欢迎 中文玩家",
            "-XX:+UseSerialGC"
        ]
    );
}

#[test]
fn 旧配置布尔值原样读取并往返保存() {
    for 开启 in [true, false] {
        let 原文 = serde_json::json!({
            "server": {
                "jvm": {
                    "xms": "128M",
                    "xmx": "768M",
                    "use_preset": 开启,
                    "extra_args": ["-D消息=中文"]
                }
            }
        });
        let 配置: Config = serde_json::from_value(原文).unwrap();
        assert_eq!(配置.server.jvm.use_preset, 开启);
        let mut 预期 = vec!["-Xms128M", "-Xmx768M"];
        if 开启 {
            预期.push("-XX:+UseG1GC");
        }
        预期.push("-D消息=中文");
        assert_eq!(配置.server.jvm.expand(), 预期);
        let 保存 = serde_json::to_value(&配置).unwrap();
        assert_eq!(保存["server"]["jvm"]["use_preset"], 开启);
        let 重读: Config = serde_json::from_value(保存).unwrap();
        assert_eq!(重读.server.jvm.expand(), 预期);
    }
}

#[test]
fn 旧配置缺省字段沿用默认堆与开启值() {
    let 配置: Config = serde_json::from_str(r#"{"server":{"jvm":{}}}"#).unwrap();
    assert!(配置.server.jvm.use_preset);
    assert_eq!(
        配置.server.jvm.expand(),
        ["-Xms4G", "-Xmx8G", "-XX:+UseG1GC"]
    );
    let 关闭: JvmConfig = serde_json::from_str(r#"{"use_preset":false}"#).unwrap();
    assert_eq!(关闭.expand(), ["-Xms4G", "-Xmx8G"]);
}
