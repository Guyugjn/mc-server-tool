//! 使用本机 JDK 与自建打印器校验实际参数，不执行用户 JAR。
use super::*;

#[test]
#[ignore = "需要本机 JDK；仅创建并运行隔离参数打印器"]
fn 真实_java_参数文件与平台脚本逐字一致() {
    let directory = std::env::temp_dir().join(format!(
        "mcst_java_中文 空格_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&directory).unwrap();
    let path = std::env::var_os("PATH").expect("真实Java测试需要PATH中的JDK");
    let compiler = format!("javac{}", std::env::consts::EXE_SUFFIX);
    let java_name = format!("java{}", std::env::consts::EXE_SUFFIX);
    let jar_name = format!("jar{}", std::env::consts::EXE_SUFFIX);
    let bin = std::env::split_paths(&path)
        .find(|bin| {
            bin.join(&compiler).is_file()
                && bin.join(&java_name).is_file()
                && bin.join(&jar_name).is_file()
        })
        .expect("真实参数测试需要同一JDK中的java、javac与jar");
    let java_path = bin.join(java_name);
    assert!(java_path.is_absolute(), "JDK工具必须使用明确的绝对路径");
    let java = java_path.as_path();
    let javac = bin.join(compiler);
    let jar = bin.join(jar_name);
    let values = [
        "欢迎 中文玩家",
        "C:\\中文 路径\\尾部\\",
        "他说\"你好\"，'单引号'",
        "#不是注释 # second",
        "前\t后\n换行\r回车\u{c}换页",
        "%PATH% ! & | < > ^ $() `text` * ?",
    ];
    let mut arguments = vec!["-Xms32M".into(), "-Xmx64M".into()];
    arguments.extend(
        values
            .iter()
            .enumerate()
            .map(|(i, value)| format!("-Dp{i}={value}")),
    );
    let authority = render_jvm_argfile(&arguments).unwrap();
    std::fs::write(directory.join("user_jvm_args.txt"), &authority).unwrap();
    std::fs::write(
        directory.join("variables.txt"),
        "XMS=32M\nXMX=64M\nEXTRA_JVM_ARGS=-Dlegacy=bad\nAUTO_RESTART=0\n",
    )
    .unwrap();
    std::fs::write(
        directory.join("JvmPrinter.java"),
        r#"
public class JvmPrinter {
  public static void main(String[] args) {
    if (System.getProperty("legacy") != null) throw new AssertionError("legacy");
    for (int i=0; i<6; i++) {
      String value = System.getProperty("p" + i);
      StringBuilder line = new StringBuilder("p" + i + "=");
      for (int j=0; j<value.length(); j++) {
        if (j>0) line.append(',');
        line.append(String.format("%04x", (int)value.charAt(j)));
      }
      System.out.println(line);
    }
  }
}
"#,
    )
    .unwrap();
    for (program, args) in [
        (
            javac.as_path(),
            vec!["-encoding", "UTF-8", "JvmPrinter.java"],
        ),
        (
            jar.as_path(),
            vec![
                "--create",
                "--file",
                "fabric-server-launch.jar",
                "--main-class",
                "JvmPrinter",
                "JvmPrinter.class",
            ],
        ),
    ] {
        let output = crate::proc::hidden_output(program)
            .args(args)
            .current_dir(&directory)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}：{}",
            program.display(),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let launch = RuntimeLaunch::FabricJar(crate::installer::FABRIC_LAUNCH_JAR.into());
    let scripts = build_all(&launch, java);
    for (name, body) in [
        (BAT_NAME, &scripts.bat),
        (PS1_NAME, &scripts.ps1),
        (SH_NAME, &scripts.sh),
    ] {
        std::fs::write(directory.join(name), to_file_bytes(body, name)).unwrap();
    }
    #[cfg(windows)]
    let commands = [
        (
            "powershell.exe",
            vec![
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                PS1_NAME,
            ],
        ),
        ("cmd.exe", vec!["/d", "/c"]),
    ];
    #[cfg(unix)]
    let commands = [("sh", vec![SH_NAME])];
    for (program, args) in commands {
        let mut command = crate::proc::hidden_output(program);
        command.args(args).current_dir(&directory);
        #[cfg(windows)]
        if program == "cmd.exe" {
            use std::os::windows::process::CommandExt;
            command.raw_arg("\"启动服务器.bat\"");
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{program}：{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let text = String::from_utf8_lossy(&output.stdout);
        for (index, value) in values.iter().enumerate() {
            let expected = format!(
                "p{index}={}",
                value
                    .encode_utf16()
                    .map(|unit| format!("{unit:04x}"))
                    .collect::<Vec<_>>()
                    .join(",")
            );
            assert!(
                text.lines().any(|line| line.trim() == expected),
                "{program} 缺少逐字结果 {expected}：{text}"
            );
        }
        assert_eq!(
            std::fs::read_to_string(directory.join("user_jvm_args.txt")).unwrap(),
            authority
        );
        assert!(
            !std::fs::read_dir(&directory).unwrap().any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".jvm-")),
            "临时参数文件必须清理"
        );
    }
    #[cfg(windows)]
    {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let temporary = native_argfile::prepare(java, &directory).await.unwrap();
            let argument = temporary.argument();
            let argument_text = argument.to_str().unwrap();
            assert!(
                argument_text.is_ascii(),
                "中文输出目录不能进入 Java @文件引用：{argument_text}"
            );
            assert!(argument_text.starts_with("@.jvm-"));
            assert_eq!(
                Path::new(&argument_text[1..]).components().count(),
                1,
                "参数文件引用必须是当前目录内的单段相对文件名"
            );
            let file = directory.join(&argument_text[1..]);
            let bytes = std::fs::read(&file).unwrap_or_else(|error| {
                panic!("原生转码返回但临时文件不可读：{}：{error}", file.display())
            });
            assert!(
                !bytes.is_empty(),
                "原生临时参数文件不得为空：{}",
                file.display()
            );
            println!(
                "原生临时文件存在，{}字节，参数={}，工作目录={}",
                bytes.len(),
                argument_text,
                directory.display()
            );
            let version = crate::proc::hidden_output(java)
                .args(["-Xms16M", "-Xmx32M", "-version"])
                .output()
                .unwrap();
            println!("实际Java版本：{}", String::from_utf8_lossy(&version.stderr));
            let output = crate::proc::hidden_output(java)
                .arg(argument)
                .arg("JvmPrinter")
                .current_dir(&directory)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "原生转码参数：{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                String::from_utf8_lossy(&output.stdout)
                    .contains("p0=6b22,8fce,0020,4e2d,6587,73a9,5bb6")
            );
            temporary.cleanup().unwrap();
            std::fs::write(directory.join("user_jvm_args.txt"), [0xff, 0xfe, 0xff]).unwrap();
            let Err(error) = native_argfile::prepare(java, &directory).await else {
                panic!("非法UTF-8参数文件不得启动");
            };
            assert!(error.contains("准备 Java 参数文件失败"), "{error}");
            assert!(!std::fs::read_dir(&directory).unwrap().any(|entry| {
                entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".jvm-")
            }));
        });
    }
    std::fs::remove_dir_all(directory).unwrap();
}
