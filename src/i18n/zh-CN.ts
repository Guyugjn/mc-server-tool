/**
 * 中文语言包。
 *
 * 键名规则：`模块.位置.含义`，全小写，用点分隔。
 * 分组顺序与界面结构一致，方便对照查找。
 *
 * 占位符用 `{name}` 形式。`t()` 会做类型校验，
 * 所以占位符写错或漏传都会在编译期报错。
 *
 * 文案原则：
 * - 说人话，不堆术语
 * - 需要用户做决定的地方，把后果说清楚
 * - 报错要讲「怎么办」，而不只是「哪里错了」
 */

export const zhCN = {
  "detail.overrideEffective": "当前生效的人工改判：{scope}",
  "detail.overrideRevoke": "撤销「{scope}」改判",
  "detail.overrideShadowed": "已保存「{scope}」改判；当前文件仍以「{effective}」改判为准。",
  "table.filter.label": "分类筛选",
  "ap.palette.fromCustom": "由你指定",
  "ap.palette.applyFailed": "未能应用自定义主色，已保留先前的颜色。",
  "build.copyDirs.loaderManaged": "加载器运行时目录由官方安装生成，不能从客户端复制。",
  "build.copySpecs.title": "高级复制规格",
  "build.copySpecs.count": "已选 {count} 条复制规格",
  "build.copySpecs.hint": "本实例使用配置中的高级复制规格，不再沿用整目录选项。包含和排除按文件相对路径的子串匹配，排除优先；全部取消表示本次不复制这些内容。",
  "build.copySpecs.route": "{source} → {target}",
  "build.copySpecs.root": "根目录",
  "build.copySpecs.filters": "包含：{include}；排除：{exclude}；{scope}",
  "build.copySpecs.all": "全部",
  "build.copySpecs.none": "无",
  "build.copySpecs.recursive": "包含子目录",
  "build.copySpecs.topOnly": "仅当前层",
  "build.copySpecs.worldBlocked": "已选择单个存档，本次不能使用这条规格复制所有存档、整个实例或写入 World。",
  "build.copySpecs.managedBlocked": "这条复制规格涉及模组目录、加载器运行时目录、顶层 JAR 或启动工件，本次不会执行。",
  "results.exportDiagnostic": "完整本机诊断",
  "results.exportDiagnosticHint": "包含本机路径、完整证据和改判备注，仅用于本机排查。",
  "results.exportShareHint": "默认分享版仅包含基础分类信息，不含路径、完整证据和改判备注。",
  "log.exportDiagnostic": "导出完整本机诊断",
  "log.exportDiagnosticHint": "完整日志可能包含本机目录、查询内容和来源详情，仅用于本机排查。",
  "log.exportShareHint": "自动保存到 data/输出/分类日志。默认只导出级别、类别、序号和时间。",
  "export.failedFormat": "{format}：{reason}",
  "export.partial": "已生成 {count} 个文件，另有 {failed} 种格式失败。",
  "export.failed": "没有生成文件。",
  "export.openFolder": "打开导出目录",
  "export.openFile": "打开文件",
  "drop.unavailable": "拖放没有启用成功。请使用页面上的选择目录或导入按钮。",
  "history.loadFailed": "无法恢复上次分类：{detail}。原记录未被修改，可重新完整分类。",
  "scan.clientList.custom": "使用个人名单",
  "scan.clientList.builtin": "使用内置名单",
  "repair.title": "逐轮修复启动失败",
  "repair.intro": "先查看建议，再决定是否更改。每轮只处理一个文件，修改的是本次服务端输出，不会改动客户端实例。",
  "repair.unavailable": "本次没有可用的修复会话。若只生成了 ZIP，请改为保留服务端目录后重新生成。",
  "repair.zip": "已有 ZIP 不会随修复或撤销更新。",
  "repair.preview": "预览本轮修复",
  "repair.round": "修复第 {round} 轮（最多 {max} 轮）",
  "repair.move": "暂时移出服务端模组目录",
  "repair.script": "暂时移出 KubeJS 脚本目录",
  "repair.restore": "补回缺少的模组",
  "repair.reason": "判定依据",
  "repair.from": "来源",
  "repair.to": "目标",
  "repair.launchWarning": "确认后会执行上述文件操作，并实际启动服务端验证一次；不会自动开始下一轮。",
  "repair.apply": "确认应用并重新验证",
  "repair.decline": "本轮不处理",
  "repair.undo": "撤销最近一轮文件操作",
  "repair.undoHint": "请在开始新生成或退出程序前使用一键撤销。撤销不会再次开服；旁置位置及操作记录保存在输出目录中。",
  "repair.history": "文件操作记录",
  "repair.entry": "第 {round} 轮 · {operation} · {name}",
  "repair.undone": "已撤销",
  "repair.applied": "已应用",
  "repair.audit": "打开修复记录",
  "repair.verifyHistory": "修复后的启动验证",
  "repair.running": "正在应用修复并验证启动…",
  "repair.previewing": "正在核对本轮修复建议…",
  "repair.undoing": "正在撤销文件操作…",
  "repair.stopped": "停止逐轮修复：{reason}",
  "repair.refreshError": "{reason}。请重新预览，核对当前记录后再操作。",
  "repair.invalid": "返回的修复记录与本次构建不符",
  "repair.cancelFailed": "服务端尚未接受停止请求，请稍后再试。",
  "repair.initialResult": "此处为初次生成结果；修复后的状态请查看修复记录。",
  "launchAttempts.title": "逐轮启动记录",
  "launchAttempts.round": "第 {count} 轮",
  "launchAttempts.phase.configuration": "生成默认配置",
  "launchAttempts.phase.verification": "验证启动",
  "launchAttempts.duration": "耗时 {seconds} 秒",
  "launchAttempts.exit": "退出码",
  "launchAttempts.noExit": "未提供",
  "launchAttempts.truncated": "本轮日志已截断，记录可能不完整",
  "launchAttempts.openLog": "打开本轮日志",
  "launchAttempts.openRecord": "打开观察记录",
  "launchAttempts.reason.ready": "已就绪并正常结束",
  "launchAttempts.reason.configuration-generated": "默认配置已生成",
  "launchAttempts.reason.exited-before-ready": "就绪前退出",
  "launchAttempts.reason.abnormal-exit": "异常退出",
  "launchAttempts.reason.timed-out": "启动超时",
  "launchAttempts.reason.forced-stop": "强制结束",
  "launchAttempts.reason.cancelled": "已取消",
  "launchAttempts.reason.infrastructure-error": "验证基础设施错误",
  "diag.mixinCandidates": "Mixin 候选定位",
  "diag.mixinHint": "仅为日志与归档的对应线索，不自动改判或删除模组。",
  "diag.mixinConfiguration": "配置名称",
  "diag.mixinClass": "完整类名",
  "diag.mixinUnknown": "匹配线索",
  "diag.warnings": "诊断限制与警告",
  "diag.reportIntro": "以下为 Minecraft 服务端启动失败的开服检测结果，请协助定位原因并给出修复步骤。",
  "diag.expand": "展开",
  "diag.collapse": "收起",
  "ov.scope.file": "仅当前文件",
  "ov.scope.versionLoader": "当前版本与加载器",
  "ov.scope.all": "全部版本",
  "ov.scope.context": " · {version} · {loader}",
  "ov.scope.hash": " · SHA-256 {hash}…",
  "ov.scope.legacyHint": "旧版记录按全部版本保留；如需缩小范围，请从具体扫描文件重新改判。",
  "detail.overrideScope": "改判适用范围",
  "detail.overrideScopeHint": "默认只用于当前模组版本与加载器；精确文件按完整内容摘要匹配。",
  "packImport.title": "导入整合包",
  "packImport.description": "选择 CurseForge ZIP 或 Modrinth 整合包，导入完成后载入实例并继续分类，不会自动扫描。",
  "packImport.choose": "选择整合包",
  "packImport.filter": "整合包文件",
  "packImport.browserDrop": "浏览器无法读取整合包的本机路径，请在桌面程序中选择文件导入。",
  "packImport.locked": "其他任务正在进行，请结束后再导入。",
  "packImport.closeBusy": "请等待整合包导入和实例载入结束；如果仍在导入，也可以先停止。",
  "packImport.success": "整合包文件已导入",
  "packImport.loadingInstance": "正在载入实例…",
  "packImport.loadFailed": "实例载入失败。整合包文件已保留，可以只重试载入。",
  "packImport.loadNotSelected": "未能选中导入的实例。",
  "packImport.loadInactive": "已载入过此实例，当前选择的是其他实例。",
  "packImport.next": "实例已载入，请继续分类模组。",
  "packImport.retryLoad": "重试载入实例",
  "packImport.counts": "已完成 {completed}/{total}，复用 {reused} 个文件",
  "packImport.openWorkspace": "打开工作目录",
  "packImport.retry": "重试导入",
  "packImport.cancelling": "正在停止导入",
  "packImport.cancelRejected": "未能停止导入；如果任务仍在运行，可以再次点击停止。",
  "packImport.cancelFailed": "未能停止导入：{detail}。如果任务仍在运行，可以再次点击停止。",
  "packImport.cancelled": "导入已停止",
  "packImport.failed": "导入失败",
  "packImport.warnings": "导入提示",
  "packImport.phase.preparing": "准备导入",
  "packImport.phase.extracting": "解压覆盖文件",
  "packImport.phase.resolving": "解析下载清单",
  "packImport.phase.downloading": "下载整合包文件",
  "packImport.phase.verifying": "核验导入文件",
  "packImport.phase.finished": "导入完成",
  "dependency.title": "依赖预检",
  "dependency.description": "请核对各组明细后再确认。预览基于本次分类快照，不会自动修复问题。正式生成前仍会核对原文件内容和改判状态。",
  "dependency.findingCounts": "已检查 {checked} 个模组 · 错误 {errors} · 警告 {warnings} · 待核对 {unknown}",
  "dependency.groupCount": "{label}（{count} 条）",
  "dependency.group.unknown": "其他待核对",
  "dependency.group.platform": "平台版本待核对",
  "dependency.dependency": "依赖",
  "dependency.required": "要求版本",
  "dependency.actual": "当前版本",
  "dependency.confirm": "我已核对全部问题，仍要继续生成",
  "dependency.continue": "确认并继续生成",
  "dependency.pageStatus": "第 {page} / {pages} 页",
  "dependency.previousPage": "上一页",
  "dependency.nextPage": "下一页",
  "dependency.review": "查看本次依赖预检",
  "dependency.unknown": "未知",
  "dependency.severity.error": "错误",
  "dependency.severity.warning": "警告",
  "dependency.severity.unknown": "待核对",
  "dependency.version.any": "不限版本",
  "dependency.version.all": "须同时满足：{parts}",
  "dependency.version.anyOf": "满足任一：{parts}",
  "dependency.version.part": "「{part}」",
  "dependency.version.separator": "、",
  "src.credential.title": "CurseForge 本机凭据",
  "src.credential.description": "自动导入 CurseForge 整合包需要本机密钥，并从官方核对工件及下载。没有密钥时，请通过官方渠道手动导入。关闭 CurseForge 来源后不会访问。",
  "src.credential.notice": "密钥保存在 Windows 当前用户的本机凭据管理器中，不随便携目录、配置或报告导出，只发送给 CurseForge 官方接口。",
  "src.credential.legacyNotice": "检测到旧版明文凭据文件，程序不会读取或使用它。请先选择移除，再重新保存密钥；若曾分享旧目录，请在 CurseForge 轮换旧密钥。",
  "src.credential.legacyRemove": "删除残留明文密钥",
  "src.credential.legacyRemoving": "正在删除残留密钥…",
  "src.credential.unsupported": "当前平台不支持安全保存本机凭据。可以通过官方渠道手动导入整合包。",
  "src.credential.scanLabel": "允许分类时使用此密钥查询官方文件指纹",
  "src.credential.scanNotice": "仅在分类选用 CurseForge 并获得授权时，向官方发送密钥和文件指纹，不上传文件。指纹只核对文件身份，不判定侧别；网页核查无需密钥。更改从下一轮生效，不影响整合包导入；更换密钥后须重新授权。",
  "src.credential.scanFailed": "无法更改扫描授权，请重试。",
  "src.credential.label": "新的 CurseForge API 密钥",
  "src.credential.placeholder": "输入新的密钥，已有密钥不会读回",
  "src.credential.configured": "已配置本机密钥",
  "src.credential.missing": "尚未配置本机密钥",
  "src.credential.reading": "正在读取配置状态…",
  "src.credential.save": "保存本机密钥",
  "src.credential.remove": "移除本机密钥",
  "src.credential.saving": "正在保存…",
  "src.credential.removing": "正在移除…",
  "src.credential.saved": "本机密钥已保存，输入框已清空。",
  "src.credential.removed": "本机密钥已移除。",
  "src.credential.saveFailed": "保存本机密钥失败，请检查数据目录权限后重新输入。",
  "src.credential.removeFailed": "移除本机密钥失败，请检查数据目录权限后重试。",
  "src.credential.readFailed": "无法读取本机凭据状态，可重试或重新保存、移除本机凭据。",
  "src.credential.invalid": "密钥应为 16 至 2559 字节的可见 ASCII 字符，不得含空格、换行或控制字符。",
  "src.credential.desktopOnly": "仅桌面程序可以设置本机凭据。",
  "src.credential.retry": "重新读取状态",

  /* ═══════════════ 通用 ═══════════════ */

  "drop.oneDirectory": "请一次只拖入一个文件夹。",
  "drop.onePack": "请一次只拖入一个整合包文件，不要混入其他文件或目录。",
  "pathCheck.title": "检查所选路径",
  "pathCheck.suggestion": "可能需要的位置：{path}。如需使用，请重新选择。",
  "pathCheck.chooseAgain": "重新选择",
  "pathCheck.continue": "仍使用此路径",
  "pathCheck.javaExecute": "检查 Java 版本会运行你选择的程序。请仅选择你信任的 Java 程序，是否继续？",
  "common.loading": "加载中…",
  "common.cancel": "取消",
  "common.close": "关闭",
  "common.clear": "清空",
  "common.browse": "浏览…",
  "common.retry": "重试",
  "common.copyFileName": "复制文件名",
  "common.dash": "—",
  "common.clearSearch": "清除搜索",
  "common.viewAll": "查看全部分类",
  "common.expand": "展开详情",
  "common.collapse": "收起详情",
  "common.recommended": "推荐",

  /* ═══════════════ 通用：错误与提示 ═══════════════ */

  "error.browserPreview":
    "当前处于网页预览环境，无法读取本地文件与导出。请使用桌面版。",
  "error.configIo": "配置读写异常：{detail}",
  "error.notInTauri": "当前处于网页预览环境，无法读取本地文件。",
  "error.withNextStep": "{detail}。请参考下方建议。",
  "error.saveFailed": "保存失败：{detail}",
  "error.loadFailed": "读取失败：{detail}",
  "error.unknown": "未知原因",
  "error.initFailed":
    "后台初始化未完成：{detail}。部分功能可能不可用，例如联网查询。请点「重试」；若反复失败，请联系支持并提供日志。",
  "error.cacheStartupFailed": "磁盘查询缓存不可用：{detail}。仍可进行分类和联网查询；请点「重试」恢复缓存。",
  "error.initRetryFailed": "重试仍未成功。请提供日志以便排查。",
  "error.workspaceFailed": "此工作区未能加载或正常显示。其他工作区仍可使用。",
  "error.copyWorkspaceDiagnostic": "复制故障信息",

  /* ═══════════════ 通知 ═══════════════ */

  "notice.close": "关闭提示",
  "notice.copiedFileName": "已复制文件名",
  "notice.copiedText": "已复制到剪贴板",
  "notice.copyFailed": "复制失败：{detail}",
  "notice.openFailed": "打开失败：{detail}",
  "notice.revealed": "已在资源管理器中定位",
  "notice.revealFailed": "定位失败：{detail}",
  "notice.configSaved": "设置已保存",
  "notice.initRetried": "初始化已完成，联网查询可用",
  "notice.workspaceDiagnosticCopied": "故障信息已复制。",
  "notice.resultCleared": "已清空结果",
  "notice.resultClearFailed": "清空失败：{detail}，界面已保留原结果",
  "notice.summaryCopied": "已复制摘要",
  "notice.overrideSet": "已改判为「{side}」",
  "notice.overrideCleared": "已恢复为自动判定",
  "notice.exported": "已导出 {count} 个文件",

  /* ═══════════════ 长任务状态 ═══════════════ */

  "task.running": "进行中",
  "task.cancelling": "正在停止，等待当前请求结束",
  "task.cancelled": "已停止 · 已处理 {count} 个",
  "task.failed": "{title}失败",
  "task.retry": "重试",
  "task.viewLog": "查看日志",
  "task.openDir": "打开目录",
  "task.scanTitle": "扫描",
  "task.buildTitle": "构建",
  "task.completedCount": "{title} · 已完成 {done} / {total}",
  "task.percentValue": "{percent}%",
  "task.scanRead": "已读 {count} 个",
  "task.scanPending": "待确认 {count}",
  "task.etaUnknown": "本阶段剩余时间未知",
  "task.etaCalculating": "正在采样，暂无法估算剩余时间",
  "task.etaRemaining": "本阶段预计剩余约 {duration}",
  "task.etaStalled": "暂未推进，剩余时间暂不可估算",
  "task.scanAwaitOnline": "正在等待联网结果，暂无法估时",
  "task.scanAwaitRecheck": "正在等待复筛结果，暂无法估时",
  "task.scanAwaitNext": "本阶段已处理完，等待后续处理",
  "task.scanFinalizing": "正在收尾，尚未完成",
  "task.scanCopyPhase": "复制分类副本",
  "task.scanCopyingOutput": "复制完成后可查看结果",
  "task.etaSoon": "10 秒以内",
  "task.warning.scanRunning": "扫描期间请勿更改、移动或删除正在扫描的文件。",
  "task.warning.buildRunning": "生成期间请勿更改、移动或删除输入文件及输出目录中的文件。",
  "task.warning.scanTitle": "扫描已中断",
  "task.warning.buildTitle": "生成已中断",
  "task.warning.scanMessage": "扫描未正常完成，请检查原因后重新扫描。",
  "task.warning.buildMessage": "生成未正常完成，输出目录中的文件可能不完整，请检查后重新生成。",
  "task.warning.cancelled": "操作已停止。",
  "task.warning.confirm": "确认",
  "task.warning.scanBusy": "扫描进行中，请等待完成或停止后再更换目录。",
  "task.warning.scanCancelledTitle": "扫描已停止",
  "task.warning.buildCancelledTitle": "生成已停止",
  "task.warning.scanCancelledMessage": "扫描已取消，结果可能不完整，请重新扫描。",
  "task.warning.buildCancelledMessage": "生成已取消，输出目录中的文件可能不完整，请检查后重新生成。",
  "task.warning.cancelFailedTitle": "停止请求未能完成",
  "task.warning.cancelFailedMessage": "任务可能仍在运行，请继续留意任务状态。",
  "task.warning.cancelTooLate": "停止请求未能及时生效，任务已结束。",

  /* ═══════════════ 自绘标题栏 ═══════════════ */

  "titlebar.minimize": "最小化",
  "titlebar.maximize": "最大化",
  "titlebar.restore": "向下还原",
  "titlebar.close": "关闭",

  /* ═══════════════ 侧边栏 ═══════════════ */

  "sidebar.appName": "MC服务器工具",
  "sidebar.nav.classify": "分类模组",
  "sidebar.nav.classifyHint": "只判断每个模组该装在哪边，不生成服务端",
  "sidebar.nav.build": "生成服务端",
  "sidebar.nav.buildHint": "判断模组并产出一个能开服的目录",
  "sidebar.nav.settings": "设置",
  "sidebar.nav.settingsHint": "数据源与偏好",

  /* ── 侧栏分组 ──
     用户要求「侧边栏分为两个不同的功能」：
       ① 分类模组：只分类，终点是结论
       ② 生成服务端：也分类，但终点是服务端目录 */
  "launcher.workspace": "模组工作台",
  "launcher.navigation": "工作空间",

  /* ═══════════════ 分类模块：工具栏 ═══════════════ */

  "classify.startScan": "开始分类",
  "classify.stop": "停止",
  "classify.clearResult": "清空结果",
  "classify.preparing": "准备中…",
  "classify.stopping": "正在停止…",
  "classify.done": "完成，共 {count} 个",
  "classify.stopped": "已停止，共处理 {count} 个",
  "classify.restoredHint":
    "显示的是上次扫描的结果（{when}）。目录或模组有改动时，请重新分类。",

  /* ── 页面级标题（第 18.2 节第 4 点：标题 + 副标题） ── */

  "classify.title": "分类模组",

  /* ═══════════════ 分类模块：二级标签 ═══════════════ */

  "classify.tab.results": "分类结果",
  "classify.tab.logs": "分类日志",
  "classify.tab.about": "判定说明",
  "classify.steps.navigation": "分类步骤",
  "classify.steps.pick": "选择目录",
  "classify.steps.scan": "扫描模组",
  "classify.steps.pickHint": "选择客户端的 mods 文件夹。原文件不会被改动。",
  "classify.directory.current": "当前模组目录",
  "classify.steps.ready": "准备就绪，开始后会扫描目录内的模组。",
  "classify.steps.needDirectory": "请先选择模组目录。",
  "classify.steps.needScan": "请先完成当前目录的模组扫描。",
  "classify.steps.readOnly": "当前只能查看已读取的结果。重新完成扫描后，可改判或导出报告。",
  "classify.closeSaving": "分类结果正在保存，请等本轮结束后再关闭。",
  "classify.steps.saving": "正在核验并保存分类结果…",
  "classify.steps.copying": "正在复制…",
  "classify.steps.copyingLocked": "分类已提交，副本复制不能中途停止。",
  "classify.steps.busy": "请先等待其他任务结束。",
  "classify.steps.goScan": "前往扫描",
  "classify.steps.retryNext": "可先查看分类日志，处理问题后再试。",
  "classify.steps.goResults": "查看分类结果",

  /* ═══════════════ 分类模块：结果页 ═══════════════ */

  "results.empty.title": "先选一个 mods 目录",
  "results.empty.desc":
    "在上方选择整合包的 mods 目录，然后点「开始分类」。程序不会改动原目录里的任何文件。",

  "results.autoSaved": "已保存分类副本",
  "results.openAutoOutput": "打开本次输出",
  "results.changeDirectory": "更换目录",
  "results.moreActions": "更多操作",
  "results.autoSaveError": "分类已完成，副本未全部保存：{reason}",
  "results.autoSaveDetails": "查看未复制的文件",
  "results.noMods": "未发现模组，未创建输出目录。",
  "results.status.scanning": "分类中 · 已读取 {total} 个",
  "results.status.complete": "分类完成 · {total} 个 · {seconds} 秒",
  "results.status.restored": "上次结果 · {total} 个 · {seconds} 秒",
  "results.status.cancelled": "已停止 · {total} 个 · {seconds} 秒",
  "results.status.review": "{count} 个需检查",


  "results.export": "导出报告",
  "results.exportTitle": "选择导出格式",
  "results.exportCsv": "CSV",
  "results.exportCsvHint": "可用表格软件打开",
  "results.exportJson": "JSON",
  "results.exportJsonHint": "结构化数据，便于程序读取",
  "results.exportSummary": "摘要 TXT",
  "results.exportSummaryHint": "纯文本，便于分享",
  "results.exportHtml": "HTML",
  "results.exportHtmlHint": "可在浏览器中打开",
  "results.exportMarkdown": "Markdown",
  "results.exportMarkdownHint": "适用于论坛与文档",
  "results.exportNow": "导出报告",
  "results.exportLocation": "报告自动保存到 data/输出/分类报告。",
  "results.exported": "已导出 {count} 个文件：",
  "results.exportNeedDesktop": "导出需要在桌面版中使用。",
  "results.exportConfigUnavailable": "设置未就绪，暂时不能导出。",
  "results.exportNeedFormat": "请至少选择一种报告格式。",


  /* ── 异常汇总条（第 6.1 节：把孤立徽章改成可点击的汇总条） ── */

  "results.check.title": "需要检查：{parts}",
  "results.check.partUnresolved": "{count} 个待确认",
  "results.check.previousUnresolved": "上次分类：{count} 个待确认",
  "results.check.partContested": "{count} 个来源有分歧",
  "results.check.partDamaged": "{count} 个文件无法读取",
  "results.check.partDependency": "{count} 个依赖关系需要核对",
  "results.check.only": "只看需要检查",
  "results.check.clear": "显示全部",


  "results.complete.gotoBuild": "生成服务端",
  "results.next.empty": "请确认所选目录包含模组 JAR，或更换目录。",
  "results.next.archiveError": "可查看未复制的文件，处理问题后重新分类。",
  "results.status.previousBatch": "显示上次完整结果 · {total} 个",
  "results.status.partial": "已读取的条目 · {total} 个",

  /* ── 结果搜索 ── */

  "results.noMatchDetail": "在「{filter}」分类中没有找到含「{query}」的模组。",
  "results.noMatchAll": "所有分类中都没有找到含「{query}」的模组。",
  "results.copySummary": "复制摘要",

  /* ── 仅重扫待确认（第 20.3.2 节） ── */

  "results.recheckPending": "重新核查这 {count} 个待确认项",
  "results.recheckPendingHint":
    "沿用上次的目录，只对仍为待确认的条目重新查询，耗时显著低于全量扫描。",
  "results.recheckPendingEmpty": "当前没有待确认项，无需重新核查。",

  /* ═══════════════ 分类模块：表格 ═══════════════ */

  "table.empty.title": "暂无分类结果",
  "table.empty.desc":
    "选择一个 mods 目录后点「开始分类」。程序会先读取每个 jar 的元数据，能由本地信息判定的直接给出结论，其余再联网核对。",
  "table.noMatch.title": "没有符合条件的条目",
  "table.noMatch.desc": "请调整筛选条件或清除搜索词。",

  "table.filter.all": "全部",
  "table.filter.both": "两端都需要",
  "table.filter.client": "仅客户端",
  "table.filter.unresolved": "待确认",
  "table.searchPlaceholder": "输入模组名、ID 或其他关键词",
  "table.searchLabel": "搜索模组",
  "table.searchMatches": "匹配 {count} 个",
  "table.searchHint": "可按模组名、文件名、ID、版本、加载器、来源或判定依据搜索。忽略大小写和全半角，空格或中文标点可分隔多个关键词，所有关键词均须匹配。",

  "table.col.mod": "模组",
  "table.col.verdict": "分类",
  "table.col.loader": "加载器",
  "table.col.reason": "判定依据",
  "table.col.source": "来源",
  "table.col.expand": "展开",

  "table.badge.manual": "手动",
  "table.action.copyName": "复制模组名：{name}",
  "table.action.searchMcmod": "在 MC 百科搜索：{name}",
  "table.contestedTitle": "来源之间存在分歧",
  "table.dependencyWarning": "依赖关系需要核对",
  "table.unreadable": "文件无法读取",
  "table.noConclusion": "所有来源都没有给出结论",
  "table.pending.inProgress": "暂未确定，分类仍在进行",
  "table.pending.manual": "由你标记为待确认",
  "table.pending.archive": "多模组打包，无法对整个文件定论",
  "table.pending.source": "部分来源查询失败、被限流或需要验证",
  "table.pending.metadata": "未读到可解析的模组描述符",
  "table.pending.evidence": "现有依据不足以判断服务端是否需要",
  "detail.pendingReason": "待确认原因",

  /* ═══════════════ 分类模块：详情面板 ═══════════════ */

  "detail.close": "关闭详情",
  "detail.override": "改判",
  "detail.overrideHint": "改判只在所选范围匹配时生效；其他版本或文件仍按正常流程核对。",
  "detail.overridden": "手动指定",
  "detail.section.meta": "元数据",
  "detail.section.supporting": "支撑依据",
  "detail.section.dissenting": "相反依据",
  "detail.section.conflicting": "互相冲突的依据",
  "detail.section.inconclusive": "查过但没有结论",
  "detail.section.path": "文件位置",
  "detail.section.actions": "快捷操作",
  "detail.reveal": "打开所在文件夹",
  "detail.revealHint": "在资源管理器中定位该 jar，便于删除或替换",
  "detail.viewSource": "查看来源",
  "detail.viewSourceFailed": "打开来源链接失败：{detail}",

  /* ── 改判备注（第 20.2.3 节） ── */

  "detail.note.label": "备注（可选）",
  "detail.note.placeholder": "记录判定理由，例如「作者声明服务端必需，缺失后启动失败」",
  "detail.note.hint": "备注会写入改判记录，并出现在导出的报告中。",
  "detail.note.save": "随改判一起保存",
  "detail.note.existing": "已记录的备注：{note}",

  /* ── 置信度说明（第 20.4.3 节） ── */

  "conf.certainHint": "本地明确证据、人工改判或已确认的规则结果",
  "conf.verifiedHint": "平台给出了符合该来源要求的明确侧别结论",
  "conf.curatedHint": "内置名单精确命中，或麦块给出了侧别结论",
  "conf.probableHint": "较可信，但没有达到较高档位的核验要求",
  "conf.hintHint": "仅供参考，不参与裁决",

  "detail.kv.loader": "加载器",
  "detail.kv.origin": "来源文件",
  "detail.kv.modId": "模组 ID",
  "detail.kv.version": "版本",
  "detail.kv.environment": "环境声明",
  "detail.kv.entrypoints": "入口点",
  "detail.kv.depSides": "依赖侧别",
  "detail.kv.size": "文件大小",
  "detail.kv.nestedJars": "内置模组",
  "detail.nestedJarsValue":
    "{count} 个（已随本 jar 一并复制，无需单独放入 mods）",
  "detail.metaWarnings": "元数据读取存在问题",
  "detail.originFromFilename": "由文件名推断（未找到可用的描述符）",

  /* ═══════════════ 分类模块：判定说明页 ═══════════════ */

  "about.description":
    "判断模组在专用服务端是否需要、可选或不适用；缺乏证据时标为待确认。每个结论都可以查看依据。",

  "about.flow.title": "判定流程",
  "about.flow.1.title": "读取元数据",
  "about.flow.1.desc":
    "打开 jar，按加载器格式依次尝试 fabric.mod.json、quilt.mod.json、neoforge.mods.toml、mods.toml、mcmod.info。均不存在时退回文件名推断，并将加载器标记为未知。",
  "about.flow.2.title": "本地判定",
  "about.flow.2.desc":
    "只采信作者显式声明、且直接表达「本模组属于哪一侧」的字段：clientSideOnly、全部平台依赖是否均为 CLIENT、environment、displayTest、入口点形状。此步骤不联网，能定论则不再继续。注意依赖块中单条 side=BOTH 不构成依据，它描述的是被依赖方需要位于哪一侧。",
  "about.flow.3.title": "联网核对",
  "about.flow.3.desc":
    "本地无法定论时，依次查麦块、Modrinth、MC 百科、CurseForge。跳过关闭的来源；已有可信且无反证的侧别结论就不再查后面的站点。",
  "about.flow.4.title": "证据裁决",
  "about.flow.4.desc":
    "汇总全部证据进行裁决，并保留相反证据。来源之间存在矛盾时会明确标出，而不是任选其一。",
  "about.flow.5.title": "人工确认",
  "about.flow.5.desc":
    "仍无定论的归为「待确认」，不做猜测。可在详情面板直接改判，按选择的文件、版本与加载器或全部版本范围保存。",

  "about.classes.title": "如何理解分类结果",
  "about.classes.p1":
    "「服务端可选」表示已有证据证明服务端支持但并非必须安装；「待确认」则表示证据不足或冲突，不能据此排除文件。",
  "about.classes.p2":
    "生成服务端时，可选模组默认保留，允许取消；如果其他保留项需要它作为硬依赖，它仍会随包复制。待确认项需要单独确认。",

  /* ═══════════════ 生成服务端模块 ═══════════════ */

  "build.workspace.directoryLabel": "客户端实例目录",
  "build.workspace.browse": "浏览目录",
  "build.workspace.chooseHint": "选择包含 mods 文件夹的客户端实例目录。",
  "build.workspace.next": "下一步：{step}",
  "build.workspace.back": "上一步",
  "build.workspace.awaitInstance": "请先选择并读取客户端实例",
  "build.workspace.helpTitle": "实例目录说明",
  "build.workspace.safeHint": "扫描只读取原始文件；生成服务端使用单独的输出目录，不会修改原实例。",
  "build.workspace.stepHint": "完成当前步骤后继续，可返回已完成步骤修改。",
  "build.workspace.currentStep": "当前步骤",
  "build.guide.instance": "确认实例版本和加载器无误后，前往分类模组。",
  "build.guide.scan": "完成分类并处理待确认项后，才能选择 Java。",
  "build.guide.java": "选择满足当前实例要求的 Java；合适的本机版本可直接使用。",
  "build.guide.options": "默认选项可直接使用。按需调整，再去核对生成计划。",
  "build.options.copyGroup": "复制内容",
  "build.options.outputGroup": "输出与打包",
  "build.options.launchGroup": "启动与许可",
  "build.guide.generate": "核对本次计划后即可开始。会先检查依赖；发现风险时，需要你确认才会继续。",
  "build.guide.network": "安装网络自检（可选）",
  "build.guide.checkingDependencies": "正在检查本次计划的模组依赖…",
  "build.guide.preflightError": "依赖检查未完成。可修正问题后再试：{detail}",
  "build.guide.finishing": "任务正在收尾，请等待生成结果。",
  "build.guide.rebuild": "再次生成",
  "build.stop": "停止",
  "build.preparing": "准备中…",
  "build.done": "完成",


  "build.section.pick": "选择客户端实例",
  "build.section.pickDesc":
    "指向整合包所在目录，其中应包含 mods、config 等文件夹。",

  /* ── 步骤 2：分类模组 ──
     「生成服务端」这条线**自己就带分类**。用户原话：
     「生成服务器的时候也会分类 MOD，但是有生成服务器的功能」。
     所以这一步不是「去别的页面看结果」，而是本页内的一次扫描。 */
  "build.section.classify": "分类模组",
  "build.section.classifyDesc":
    "生成服务端前需要先知道每个模组属于哪一侧。这一步只扫描，不改动任何文件。",
  "build.classify.run": "开始分类",
  "build.classify.rerun": "重新分类",
  "build.classify.dirHint": "将扫描：{dir}",
  "build.classify.done": "已分类 {total} 个模组",
  "build.classify.summary":
    "两端都需要 {both} 个 · 仅客户端 {client} 个 · 服务端可选 {optional} 个 · 待确认 {unresolved} 个",
  "build.classify.includeOptional": "保留 {count} 个服务端可选模组",
  "build.classify.optionalHint": "默认保留。取消后，只保留其他已选模组所必需的可选依赖，不影响待确认项的选择。",
  "dependency.optionalRetained": "因硬依赖仍保留 {count} 个服务端可选文件",
  "build.classify.pendingNote":
    "还有 {count} 个待确认。请先核对分类，或明确确认将它们一起保留到服务端。",
  "build.classify.acceptUnresolved": "保留这 {count} 个待确认项并生成",
  "build.classify.acceptUnresolvedHint":
    "这些模组的服务端需求尚未确认，可能存在证据冲突。确认后会与两端都需要的模组一起复制，待确认标签和证据保持不变；若开服失败，请根据检测结果进一步核对。",
  "build.classify.needScan": "请先完成当前实例的模组分类。",
  "build.classify.needReview": "请确认待确认项的处理方式后再生成。",
  "build.classify.empty": "所选目录未发现模组，请检查目录后重新分类。",
  "build.classify.incomplete": "分类已停止，请重新分类完成后再生成。",
  "build.section.options": "配置生成选项",
  "build.section.generate": "生成服务端",

  /* ── 步骤状态（第 7.1 节：已完成折叠 / 当前展开 / 未开始锁定） ── */

  "build.status.done": "已完成",
  "build.status.current": "当前",
  "build.status.locked": "待开始",
  "build.locked.needJava": "选择 Java 后可继续",
  "build.summary.java": "Java {major} · {path}",
  "build.summary.dirs": "已勾选 {count} 个目录",

  /* ── 实例切换提示（第 7.2 节） ── */

  "build.switched.title": "已切换客户端实例",
  "build.switched.detail":
    "已按新实例重新检查 Java 与复制目录。生成时仍会创建新的输出批次。",

  /* ── Java 版本不满足（第 7.3 / P0 节） ── */

  "build.javaTooSatisfied": "适配",
  "build.javaTooLow": "版本不满足要求",
  "build.javaUsable": "可用但不是最佳匹配",
  "build.javaBlockReason":
    "Minecraft {version} 需要 Java {required}，当前选择的是 Java {major}。请重新选择 Java {required} 或更高版本。",
  "build.javaBlockFix":
    "下一步：安装 Java {required} 或更高版本的 64 位 JDK，然后点击「重新扫描」；也可以直接手动指定 java.exe。",
  "build.javaOverride.toggle": "确认使用当前 Java 继续",
  "build.javaOverride.hint":
    "适用于本机仅安装了这一个 Java、或有意使用更高版本的情况。勾选后可继续，但服务端有较高概率在启动阶段直接退出。",

  /* ── 不支持加载器阻断（第 P2 节） ── */

  "build.loaderBlocked.quilt":
    "本程序不支持 Quilt 服务端，仅可复制模组，需要自行安装 Quilt 服务端。",
  "build.loaderBlocked.unknown":
    "未能识别加载器，无法自动生成对应的服务端。请先确认这个整合包使用的加载器。",

  "build.kv.loader": "加载器",
  "build.kv.gameVersion": "游戏版本",
  "build.kv.modCount": "模组数量",
  "build.kv.modCountValue": "{count} 个 jar",
  "build.kv.requiredJava": "需要 Java",
  "build.plan.title": "本次生成计划",
  "build.plan.loaderVersion": "{loader} · {version}",
  "build.plan.resolveAtInstall": "安装时解析版本",
  "build.plan.javaVersion": "Java {version}",
  "build.plan.modCount": "{count} 个",
  "build.plan.requiredMods": "两端都需要",
  "build.plan.optionalMods": "服务端可选",
  "build.plan.optionalByDependency": "仅保留硬依赖所需项",
  "build.plan.pendingMods": "纳入待确认",
  "build.plan.checkedCandidates": "预检模组候选",
  "build.plan.output": "交付形式",
  "build.plan.directory": "服务端目录",
  "build.plan.directoryAndZip": "服务端目录和 ZIP",
  "build.plan.zipOnly": "只输出 ZIP",
  "build.plan.download": "下载策略",
  "build.plan.mirrorFirst": "仅有官方强摘要的资源优先使用镜像",
  "build.plan.officialOnly": "仅官方来源",
  "build.plan.launch": "生成时启动",
  "build.plan.verifyAndCheck": "启动验证并提供失败诊断",
  "build.plan.willNotLaunch": "不启动",
  "build.plan.more": "查看 Java 路径、复制与写入选项",
  "build.plan.javaPath": "Java 路径",
  "build.plan.copyDirs": "复制目录",
  "build.plan.noCopyDirs": "不复制其他目录",
  "build.plan.eula": "Minecraft EULA",
  "build.plan.writeEula": "写入已同意状态",
  "build.plan.noEula": "未同意，不写入已同意状态",
  "build.plan.icon": "服务端图标",
  "build.plan.noIcon": "不生成图标",
  "build.plan.heap": "Java 堆内存",
  "build.plan.heapRange": "{min} 至 {max}",
  "build.plan.port": "服务端端口",
  "build.plan.usesFormalListening": "启动验证沿用正式 server.properties 与监听端口；可达范围取决于端口配置、防火墙和网络环境。",
  "build.installCheck.hint": "仅预查此版本的官方安装校验端点，不下载安装器、不启动服务端，也不保证实际下载或开服成功。",
  "build.installCheck.action": "检查安装网络",
  "build.installCheck.checking": "正在检查安装网络",
  "build.installCheck.ok": "官方校验端点可用：版本 {version} · {url}",
  "build.installCheck.error": "安装网络检查未通过：{detail}",
  "build.gameVersionUnknown": "（未识别）",

  /* ── Java 推荐对照表 ──
     用户要的是「各版本推荐的 Java」+「当前推荐的 Java」。
     前者是一张静态事实表（游戏版本决定 Java 主版本，与实例无关），
     后者是按当前实例算出来的那一条。两者分开显示，
     因为用户既想知道「我这个版本要几」，也想知道「别的版本要几」。 */
  "build.javaTable.title": "各游戏版本对应的 Java",
  "build.javaTable.desc":
    "Minecraft 各版本对 Java 的要求不同。下表是完整对照，当前实例命中的那一行会标出。",
  "build.javaTable.current": "当前实例",
  "build.javaTable.colGame": "游戏版本",
  "build.javaTable.colJava": "推荐 Java",
  "build.javaTable.colStatus": "状态",
  "build.javaTable.meets": "满足",
  "build.javaTable.tooLow": "不足",
  "build.javaTable.above": "高于要求",
  "build.javaTable.noInstance": "选择客户端实例后，这里会标出当前需要的那一行。",
  "build.javaRecommended": "当前推荐 Java {major}",
  "build.javaRecommendedHint":
    "这是 Minecraft {version} 要求的最低 Java 主版本。更高的版本也能用。",

  "build.loaderUnknown":
    "未能识别加载器，可能是模组版本较新，或 mods 中的 jar 无法读取。此时无法生成正确的启动脚本，建议确认后再继续。",
  "build.loaderQuilt":
    "该实例使用 Quilt。本程序的服务端仅支持 Fabric、Forge、NeoForge，不支持 Quilt。可以继续复制模组，但需要自行安装 Quilt 服务端。",

  "build.section.java": "选择 Java",
  "build.section.javaDesc":
    "程序会自动扫描系统中已安装的 Java。未找到时可手动指定 java.exe。",
  "build.rescanJava": "重新扫描",
  "build.noJava": "未找到可用的 Java。",
  "build.javaBits": "{vendor} · {arch} 位",
  "build.pickJavaManually": "手动指定 java.exe",
  "build.javaFilter": "Java 可执行文件",
  "build.javaEmptyFix":
    "按上方推荐版本安装 64 位 JDK，再点击「重新扫描」；也可以手动指定已有的 java.exe。",

  "build.section.dirsDesc": "仅列出实际存在的目录。标记为「推荐」的默认勾选。",
  "build.recommended": "推荐",
  "build.dirStat": "{count} 个文件 · {size}",
  "build.modsNotNeeded":
    "mods 目录无需勾选。程序会依据分类结果，复制必需项、选择保留的可选项及其必要依赖；待确认项需另行确认。",
  "build.dirs.modsHandled": "由模组分类处理",
  "build.dirs.usuallyNotNeeded": "通常无需上传，请按需选择",
  "build.dirs.selectAll": "全选",
  "build.dirs.clearAll": "全部不选",
  "build.dirs.total": "当前预计复制 {count} 个文件 · {size}",
  "build.dirs.selected": "已选 {selected} / {total} 个目录",

  "build.section.outDesc": "每次生成自动在程序的 data/输出/服务端 中创建新批次，不覆盖上一次的文件。",
  "build.zipAfter": "同时生成 zip",
  "build.zipAfterHint": "压缩包不含本机诊断记录，仍包含生成的配置和你选择复制的文件；分享前请先检查内容。",
  "build.zipOnly": "只输出 ZIP",
  "build.zipOnlyHint": "压缩包和本机诊断分别保存在同一批次。成功后清理展开的服务端目录；分享时请只选择核对过的压缩包。",
  "build.serverIcon": "服务端图标（可选）",
  "build.serverIconHint":
    "选择后会自动缩为 64×64 的 server-icon.png，玩家在多人游戏列表中可见。不选则不生成。",
  "build.serverIconChosen": "已选：{file}（生成时缩为 64×64）",
  "build.iconFilter": "图片",
  "build.acceptEula": "我同意 Minecraft EULA",
  "build.acceptEulaHint":
    "仅在勾选后才会写入 eula=true 并允许启动验证。EULA 地址：https://aka.ms/MinecraftEULA",
  "build.verifyLaunch": "启动验证（较慢）",
  "build.verifyLaunchHint":
    "实际启动服务端，需要先同意 EULA。验证沿用正式 server.properties 与监听端口，不隔离第三方模组；请仅运行可信模组。",
  "build.verifyNeedEula": "启动验证需要先同意 EULA",
  "build.checkLaunch": "开服检测",
  "build.checkLaunchHint":
    "实际按正式监听设置运行服务端，核对模组、Java 和内存等问题。需先同意 EULA；检测不会隔离第三方模组，请仅运行可信模组。",
  "build.optionOrderHint":
    "四个开关按风险递增排列：打包只额外生成一个文件，同意 EULA 会写入 eula=true，启动验证与开服检测会实际运行一次服务端。",

  /* ── 开服检测失败诊断页 ── */
  "diag.title": "开服检测未通过",
  "diag.openDiagnosis": "查看启动诊断",
  "diag.kind": "判定原因",
  "diag.summary": "发生了什么",
  "diag.mods": "日志中提及的模组",
  "diag.highlights": "关键报错行",
  "diag.noHighlights": "日志中未发现明显的报错行，请查看下方完整日志。",
  "diag.fullLog": "完整日志",
  "diag.previewShare": "预览分享摘要",
  "diag.copyShare": "复制分享摘要",
  "diag.copyLog": "复制日志全文",
  "diag.copied": "已复制",
  "diag.copyFailedManual": "复制失败。可选择下方文字手动复制。",
  "diag.shareMissingDependency": "缺少前置模组",
  "diag.shareClientClass": "客户端类被服务端加载",
  "diag.shareConflict": "模组冲突或版本不匹配",
  "diag.shareScript": "KubeJS 脚本报错",
  "diag.shareJava": "Java 版本不符合要求",
  "diag.shareMemory": "内存不足",
  "diag.sharePortInUse": "端口被占用",
  "diag.shareUnknown": "启动失败，原因待核对",
  "diag.shareCounts": "本机诊断记录：模组线索 {mods} 条、候选 {candidates} 项、警告 {warnings} 条、关键日志 {highlights} 行。",
  "diag.shareExcluded": "摘要不含本机路径、模组标识或原始日志。",
  "diag.copyHint": "对外排查建议先预览并复制分享摘要。完整日志可能包含本机路径或敏感信息，请核对后再分享。",
  "diag.openLog": "打开日志文件",
  "diag.dismiss": "关闭",

  "build.start": "开始生成",
  "build.needJava": "还需选择 Java",

  /* ── 完成区（第 7.6 节：结果置顶 + 自动可见） ── */

  "build.section.done": "生成完成",
  "build.doneTitle": "服务端已生成",
  "build.guide.launchFailed": "文件已生成，但未通过启动验证。请先查看诊断或本轮日志。",
  "build.kv.outDir": "输出目录",
  "build.kv.copiedMods": "复制的模组",
  "build.kv.pendingPolicy": "初始生成 · 待确认模组",
  "build.pendingNone": "没有待确认文件",
  "build.pendingIncluded": "按本轮确认带入 {count} 个，原判定不变",
  "build.kv.copiedConfigs": "复制的配置",
  "build.kv.launchVerified": "启动验证",
  "build.launchVerifiedYes": "已通过",
  "build.launchVerifiedSkipped": "没有开启验证",
  "build.launchVerifiedFailed": "验证失败",
  "build.kv.launchLog": "验证日志",
  "build.kv.zip": "压缩包",
  "build.copiedModsValue": "{count} 个",
  "build.copiedConfigsValue": "{count} 个文件",
  "build.openDir": "打开输出目录",
  "build.openZip": "打开 zip",
  "build.openLaunchLog": "打开启动日志",
  "build.openInstallLog": "打开安装日志",
  "build.openBatch": "打开本轮输出目录",
  "build.nextGenerate": "下一步：生成服务端",

  /* ═══════════════ 设置模块 ═══════════════ */

  "settings.title": "设置",
  "settings.tab.sources": "数据源",
  "settings.tab.scan": "扫描行为",
  "settings.tab.overrides": "改判记录",
  "settings.tab.about": "关于",
  "settings.tab.paths": "环境与目录",
  "settings.tab.appearance": "外观",

  /* ── 设置分区导航（左侧栏）──
     设置页的分区导航已经搬到左侧栏：进入设置模块后，侧栏从「三个模块」
     切换成「七个分区 + 返回入口」。顶部标签栏因此整条去掉，
     纵向空间全部留给表单控件。

     ⚠ `settings.nav.search` 是侧栏里的搜索框占位文案。设置项一共七个，
     看起来不需要搜索——但它是给「记得有个开关，忘了在哪一页」的场景用的，
     搜的是**分区名 + 每页的一句话说明**，不是设置项本身。 */
  "settings.nav.search": "搜索设置…",
  "settings.nav.searchEmpty": "没有匹配的设置。试试 Java、规则或日志。",
  "settings.nav.label": "设置分区",
  "settings.search.sources": "来源 并发 联网 数据库 CurseForge 密钥 API Key",
  "settings.search.scan": "缓存 重试 复筛 重扫 拖放 扫描 分类 客户端名单",
  "settings.search.overrides": "手动 人工 改判 撤销 备注",
  "settings.search.paths": "常规 目录 路径 数据 输出 归档 恢复 出厂",
  "settings.search.appearance": "外观 界面 主题 皮肤 明暗 缩放 背景 壁纸",
  "settings.search.about": "作者 版权 许可 版本 发布 检查更新",
  "settings.search.rules": "判定 分类 规则 依据 算法",
  "settings.search.environment": "Java JDK 环境 自检 检查",
  "settings.search.logs": "程序 日志 log 日志目录 排查",
  "settings.search.build": "开服 服务端 JVM 内存 加载器 端口 生成",
  "settings.search.buildLabel": "前往生成服务端",
  "settings.nav.back": "返回",
  "settings.nav.backHint": "回到上一次的模块",

  /* ── 设置分区的一句话说明（侧栏搜索匹配用）──
     与 `settings.tab.*` 分开：标签名要短（侧栏一行放得下），
     这句要长（能覆盖用户记得的关键词）。
     搜索同时匹配两者，所以「缓存」「规则」「Java」这类词都能命中。 */
  "settings.desc.sources": "麦块、Modrinth、MC百科、CurseForge 的启停与并发设置",
  "settings.desc.scan": "查询顺序、重试、缓存与复筛",
  "settings.desc.overrides": "手工改判记录与备注，可逐条撤销",
  "settings.desc.about": "程序版本、作者、仓库链接与更新检测",
  "settings.desc.paths": "记忆路径、输出目录、程序数据与恢复出厂",
  "settings.desc.appearance": "皮肤、布局大小、背景图与配色",

  /* ── 设置分组（第 8.1 节：按用户任务分组） ── */


  /* ── 设置：数据源 ── */

  "src.title": "数据源",
  "src.desc":
    "同一模组按固定顺序查询已启用的来源；不同模组可以并行。已有可信且无反证的侧别结论就不查下一站。人工改判和本地明确声明优先。",
  "src.reading": "正在读取配置…",
  "src.priorityVerified": "最高联网档",
  "src.priorityCurated": "高优先级",
  "src.priorityIdentity": "仅供核对",
  "src.priorityIdentityHint": "可核对项目或文件身份；不参与客户端、服务端侧别判定。",
  "src.priorityHint": "这是该来源可达到的最高裁决档位；没有明确方向的证据不参与裁决。",
  "src.local": "本地，不联网",
  "src.enabled": "已启用",
  "src.enableLabel": "启用 {name}",
  "src.concurrency": "{name} 并发数",
  "src.concurrencyShort": "并发",
  "src.concurrencyInvalid": "请输入 {min} 至 {max} 的整数。",
  "src.concurrencyHint": "每个来源的同时请求上限。实际请求还受最小请求间隔和全局在途上限影响，修改通常在下次扫描生效。",
  "src.defaultOn": "默认启用",
  "src.defaultOff": "默认关闭",
  "src.needProxy": "可能需要代理",
  "src.mayCaptcha": "可能遇到验证码",
  "src.noneEnabled":
    "未启用任何数据源。程序将仅使用本地元数据判断，可判定的比例很低，大部分模组会归入「待确认」。",
  "src.safetyNotice":
    "仅查询已启用的来源。每项分别显示出厂状态以及可能需要的代理或验证；开关可以随时调整。",

  /* ── 分类过程日志 ── */

  "log.focus": "专注日志",
  "log.title": "分类日志",
  "log.desc": "这次分类里每个模组发生了什么：读到什么、发过哪些查询词、各来源怎么回答。搜不到时看这里。",
  "log.filter.problems": "只看问题（{count}）",
  "log.filter.all": "全部（{count}）",
  "log.searchPlaceholder": "按模组名或内容搜索",
  "log.entries": "日志记录（最新在上）",
  "log.export": "导出",
  "log.exportOptions": "导出选项",
  "log.exported": "已导出 {count} 个文件",
  "log.exportedTo": "导出位置：{path}",
  "log.empty": "还没有日志。运行一次分类后，这里会记录每个模组的判定过程。",
  "log.noMatch": "没有匹配的日志。",
  "log.keepHint": "日志只记录本次分类的过程，重新扫描会清空。",
  "log.droppedHint": "更早的 {count} 条因超出上限已被丢弃；导出只包含当前保留的部分。",
  "log.droppedAtLeastHint": "至少 {count} 条较早日志未显示，丢弃计数正在校准；完整日志可导出。",
  "log.level.info": "信息",
  "log.level.warn": "警告",
  "log.level.error": "错误",

  /* ── 设置：扫描行为 ── */

  "build.java32Reason": "当前选择的是 32 位 Java，服务端可能因内存地址空间不足而无法启动。",
  "build.java32Fix": "建议安装并选择与游戏版本匹配的 64 位 JDK；确需继续时，请明确确认下方 Java 风险。",
  "build.java32Badge": "32 位 · 内存受限",
  "program.title": "关于 MC服务器工具",
  "program.description": "分类模组、整理服务端包，并保留可追溯的判定依据。",
  "program.fontLicense": "字体与开源许可",
  "program.fontDescription": "内置 Noto Sans SC 可变中文字体，支持离线显示，使用 SIL 开源字体许可证 1.1。",
  "program.fontLicenseExpand": "查看完整字体许可",
  "program.author": "作者",
  "program.repository": "项目仓库",
  "program.openRepository": "打开仓库",
  "program.updates": "检查更新",
  "program.updateDescription": "仅在点击时查询 GitHub 公开正式发布版本，不自动下载或安装；私有仓库或未发布版本会提示无法检查。",
  "program.check": "检查更新",
  "program.checking": "正在检查更新…",
  "program.checkFailed": "检查更新失败：{detail}",
  "program.openReleases": "打开发布页面",
  "program.notChecked": "尚未检查更新。",
  "program.available": "发现新版本 v{latest}，当前为 v{current}。请在发布页面查看说明并下载。",
  "program.current": "当前为 v{current}，公开正式版为 v{latest}，未发现更高版本。",
  "build.steps.viewing": "正在查看",
  "build.steps.pending": "未开始",
  "build.steps.keyboardHint": "方向键移动焦点，Enter 或空格打开步骤。",
  "scan.controls.selected": "已选",
  "scan.mode.title": "分类查询顺序",
  "scan.mode.local": "本地",
  "scan.mode.orderUnavailable": "本地优先；联网顺序由桌面端提供。",
  "scan.mode.hint": "跳过关闭的来源。明确结论或可信参考能确定侧别且没有反证时，不再查下一站；仅有文件身份或模糊匹配时继续。",
  "scan.retries.title": "失败重试",
  "scan.retries.desc": "单个模组查询失败后的重试次数。间隔约 1 秒、3 秒，并加入随机抖动。",
  "scan.retries.count": "{count} 次",
  "scan.retries.hint":
    "重试仅针对网络失败。「查不到这个模组」不属于失败，不会重试。",

  "scan.recheck.label": "对未查清的模组再查一轮",
  "scan.recheck.hint":
    "已确定的条目不重查——重查没有收益，只会额外消耗请求配额。复筛仍使用你已启用的来源，不会访问已关闭的站点。",

  "scan.cache.title": "缓存",
  "scan.cache.desc": "查询结果会保存到本地，同一模组再次扫描时不再联网。",
  "scan.cache.ttl": "保留时长",
  "scan.cache.custom": "自定义（{seconds} 秒）",
  "log.windowHint": "仅检索最近 {shown} 条，共 {total} 条；完整日志可导出。",
  "results.scanWarnings": "还有 {count} 条警告 · 查看详情",
  "detail.copyModName": "复制模组名",
  "detail.searchMcmod": "在 MC 百科搜索",
  "error.loggingUnavailable": "日志文件不可用：{detail}",
  "scan.cache.days": "{count} 天",
  "scan.cache.hint":
    "联网查询集中保存在本地缓存库。缓存按设定天数保留，到期后重新联网，最长 90 天。",
  "scan.cache.usage": "当前占用",
  "scan.cache.usageValue": "{entries} 个缓存文件 · {size}",
  "scan.cache.location": "缓存位置",
  "scan.cache.clear": "清空缓存",
  "scan.cache.clearing": "正在清空…",
  "scan.cache.clearedReport": "已清理 {entries} 条内存记录、{diskEntries} 条库内记录和 {files} 个旧缓存文件，释放 {size}",
  "scan.cache.clearConfirmTitle": "确认清空缓存？",
  "scan.cache.clearConfirmBody":
    "清空后下次扫描将重新联网，模组较多时可能多花几分钟。仅清理程序管理的查询与判定缓存，保留配置、人工改判、上次扫描结果和输出文件。空缓存库可保留供下次使用。",
  "scan.cache.clearConfirmYes": "确认清空",
  "scan.cache.busy": "扫描进行中，请结束后再清空缓存",
  "scan.cache.empty": "（暂无缓存文件）",
  "scan.cache.openDir": "打开缓存目录",
  "scan.cache.refresh": "刷新缓存状态",

  "scan.dropzone.label": "允许把文件夹拖进窗口",
  "scan.dropzone.hint":
    "拖入 mods 目录或整合包根目录后，程序会自动识别并开始扫描。关闭后拖放不会有任何响应。",
  "scan.clientList.label": "内置客户端模组名单",
  "scan.clientList.hint":
    "内置条目精确匹配 JAR 中的模组 ID 或别名时参与裁决；名称匹配和个人学习记录只作提示。名单开关在「数据源」。",
  "scan.clientList.stats": "当前 {active} 条有效，{excepted} 条已标为例外",
  "scan.clientList.loading": "正在读取名单…",
  "scan.clientList.unavailable":
    "无法读取名单（{detail}）。开关仍可使用，只是看不到条目数。下一步：点击「恢复内置名单」重新生成。",
  "scan.clientList.reset": "恢复内置名单",
  "scan.clientList.resetDone": "已恢复内置名单（学习记录与例外均已清除）",

  /* ── 数据位置提示（首次启动弹一次） ── */

  "dataLoc.title": "数据存储位置",
  "dataLoc.intro": "设置和生成的文件都保存在程序旁的 data 文件夹。",
  "dataLoc.dataDir": "数据目录",
  "dataLoc.openDir": "打开这个目录",
  "dataLoc.sizeExisting": "已占用 {n}",
  "dataLoc.sizeIncomplete": "已知至少占用 {n}，部分内容未能统计",
  "dataLoc.entrySizeIncomplete": "至少 {n}",
  "dataLoc.entriesIncomplete": "数据目录的条目列表不完整，下方仅显示已确认的内容。",
  "dataLoc.firstRun": "首次运行，目录已创建",
  "dataLoc.details": "查看目录内容",
  "dataLoc.unknownTitle": "目录中包含非本程序创建的内容",
  "dataLoc.unknownBody": "程序不会改动这些项目。",
  "dataLoc.gotIt": "知道了",

  /* ── 设置：判定规则（第 20.2.2 节，只读） ── */

  "rules.title": "判定规则",
  "rules.desc":
    "这里展示出厂规则，用于理解判定顺序。实际分类以当前配置为准：本地判定先于联网查询。",
  "rules.col.order": "序号",
  "rules.col.id": "规则",
  "rules.col.condition": "触发条件",
  "rules.col.verdict": "结论",
  "rules.readonly": "这是内置规则的只读说明；不会显示手动配置过的规则或词表。",
  "rules.why.main": "为什么「只有 main 入口」归为待确认而非仅客户端",
  "rules.why.mainBody":
    "许多纯客户端优化模组只声明 main 入口，但不少服务端必需的模组同样只声明 main。仅凭入口点判断会把后者误判为仅客户端，代价是服务端启动失败。",
  "rules.why.fallback": "为什么兜底规则始终给出「待确认」",
  "rules.why.fallbackBody":
    "兜底规则不做猜测。无法确定时交由人工判断，这是本工具的核心原则。",
  "rules.hints.title": "仅客户端入口词表",
  "rules.hints.body":
    "以下是程序内置词表，用于识别「仅客户端入口」：命中后置信度降为「较可信」，仍允许联网结果推翻。它不代表当前配置中的自定义规则。",
  "rules.hints.empty": "（词表为空）",
  "rules.loadFailed": "读取判定规则失败：{detail}",
  "rules.count": "共 {count} 条规则",

  /* ── 设置：改判记录 ── */

  "ov.empty.title": "暂无改判记录",
  "ov.empty.desc":
    "在分类结果的详情面板中，可将某个模组手动指定为四类之一。默认限定当前版本与加载器，也可选仅当前文件或全部版本；只有匹配所选范围的文件才沿用该记录。",
  "ov.count": "已记录 {count} 条改判",
  "ov.desc": "按模组 ID 保存。同一模组即使更换版本号与文件名，改判依然生效。",
  "ov.clearAll": "清空全部",
  "ov.confirmClear": "确认清空",
  "ov.confirmClearScope":
    "将删除全部 {count} 条改判，这些模组会按自动判定重新分类。此操作不可撤销。",
  "ov.deleteOne": "删除这条改判",
  "ov.search": "搜索模组 ID 或备注",
  "ov.col.mod": "模组 ID",
  "ov.col.verdict": "改判为",
  "ov.col.created": "记录时间",
  "ov.col.lastUsed": "最近命中",
  "ov.neverUsed": "尚未命中",
  "ov.gotoResult": "在结果中定位",
  "ov.locateFailed": "当前结果中没有该模组，可能已被删除或尚未扫描到",
  "ov.deleted": "已恢复为自动判定",
  "ov.hint":
    "删除一条改判后，该模组会按自动判定重新分类。如需立即生效，请回到分类页重新扫描。",

  /* ── 设置：服务端默认值 ── */

  "srv.download.title": "服务端资源下载",
  "srv.download.mirror": "优先使用下载镜像",
  "srv.download.hint": "仅取得可信官方强摘要的资源可优先使用镜像，校验失败后回官方。仅有官方 SHA-1 的资源通过官方 HTTPS 下载；其余资源仍交给官方安装器。",
  "srv.jvm.title": "JVM 内存",
  "srv.jvm.desc":
    "这些值会写入启动脚本。实际取值取决于你的整合包与机器内存。",
  "srv.jvm.xms": "初始堆（Xms）",
  "srv.jvm.xmx": "最大堆（Xmx）",
  "srv.jvm.hint":
    "经验值：初始堆与最大堆设为相同值，避免运行中扩容造成的卡顿。大型整合包每 100 个模组约需 2–3 GB。",

  "srv.gc.title": "G1GC 选择",
  "srv.gc.desc":
    "仅显式选择 G1 垃圾收集器，不附加性能调优项；其他 GC 行为由所选 Java 决定。",
  "srv.gc.label": "显式选择 G1GC",
  "srv.gc.hint": "开启仅增加下方列出的参数；关闭后不指定收集器。两种状态均保留堆设置与最后追加的自定义参数。",

  "srv.extra.title": "追加 JVM 参数",
  "srv.extra.desc": "每行一个，按顺序加在堆设置和可选的 G1GC 选择参数之后。",

  "srv.props.title": "server.properties 配置",
  "srv.props.desc": "仅列出会被修改的几项。其余项可在生成后直接编辑。",
  "srv.props.port": "端口",
  "srv.props.maxPlayers": "最大玩家数",
  "srv.props.viewDistance": "视距",
  "srv.props.simDistance": "模拟距离",
  "srv.props.motd": "MOTD",
  "srv.props.motdPlaceholder": "显示在服务器列表中的一行文字",
  "srv.props.onlineMode": "开启正版验证（online-mode）",
  "srv.props.onlineModeHint": "关闭后未验证的客户端也可进入，但服务器安全性下降。",


  /* ── 设置：路径 ── */

  "paths.remembered.title": "已记住的目录",
  "paths.remembered.desc": "这些是上次使用过的位置，打开软件时会自动填入。",
  "paths.modsDir": "mods 目录",
  "build.world.label": "客户端存档（可选）",
  "build.world.none": "不复制存档",
  "build.world.savesExcluded": "已选择单个存档，不会复制整个 saves 目录；取消存档选择后可恢复。",
  "build.world.loading": "正在读取客户端存档…",
  "build.world.empty": "未发现可用存档，可不选择并继续。",
  "build.world.partial": "有 {count} 项存档检查未完成；可以选择下方可用的存档，或重试。",
  "build.world.retry": "重新读取存档",
  "build.world.error": "读取存档失败：{detail}。可不选择并继续。",
  "build.world.hint": "只复制所选存档，不会移动或修改客户端原存档。请先关闭游戏，避免复制期间存档变化；若输出目录中已存在 World，将停止生成以避免覆盖。",
  "paths.clientRoot": "客户端实例",
  "paths.neverUsed": "（未使用过）",
  "paths.clearOne": "清除这条记录",

  "paths.output.title": "输出位置",
  "paths.output.desc": "服务端和导出的报告、日志保存在这里。分类副本在下方数据目录内按时间归档。",
  "paths.openOutputRoot": "打开总输出目录",
  "paths.logs.title": "程序日志",
  "paths.logs.open": "打开日志目录",

  "paths.data.title": "程序数据",
  "paths.data.desc":
    "配置、缓存、程序日志、背景图与整合包实例保存在程序旁的 data 目录，可随程序一并备份。",
  "paths.openFolder": "打开文件夹",
  "paths.files.details": "查看数据目录说明",
  "paths.unknownDir": "（未知）",
  "paths.fileConfig": "：全部设置与改判记录",
  "paths.fileResult": "：上次扫描结果",
  "paths.fileCache": "：联网查询缓存",
  "paths.warn":
    "请使用「扫描行为」里的「清空缓存」管理缓存，不要手工删除配置文件。",

  /* ── 设置：恢复出厂 ── */
  "reset.title": "恢复出厂设置",
  "reset.desc":
    "清空所有设置、客户端模组学习名单与例外、上次扫描结果、背景图、查询缓存与窗口位置，恢复到初始状态。日志会保留，便于排查问题。",
  "reset.button": "恢复出厂设置",
  "reset.confirmTitle": "确认清空所有设置？",
  "reset.confirmBody":
    "将删除：数据源开关、扫描参数、外观与背景图、服务端默认值、路径记录、全部改判记录、客户端模组学习名单与例外、上次扫描结果、查询缓存与窗口位置。此操作不可撤销，日志会保留。",
  "reset.confirmYes": "确认清空并重启界面",
  "reset.running": "正在清空…",
  "reset.done": "已恢复出厂设置，界面将回到初始状态",
  "reset.failed": "清空失败：{detail}",

  /* ── 设置：外观 ── */

  "ap.scale.title": "界面大小",
  "ap.scale.desc": "字体、按钮、表格与间距一起缩放，不改变窗口尺寸。",
  "ap.scale.current": "当前界面大小：{percent}%",
  "ap.scale.reset": "恢复 100%",
  "ap.scale.hint": "100% 为默认渲染比例。非整数缩放可能让小字发虚；希望显示更多内容时，优先选择紧凑布局。修改后自动保存。",
  "ap.layout.title": "布局大小",
  "ap.layout.compact": "紧凑布局",
  "ap.layout.standard": "标准布局",
  "ap.layout.hint": "紧凑布局缩小字号、按钮和留白。界面缩放比例可单独设置。",
  "ap.scale.failed": "界面大小调整失败：{detail}。请重试或重新启动程序。",
  "ap.skin.title": "皮肤",
  "ap.skin.darkGroup": "黑色系",
  "ap.skin.lightGroup": "白色系",
  "ap.skin.desc": "五个系列，各有深浅两款。切换界面配色、边缘与高光，不改变已选择的壁纸及图片参数。",
  "ap.skin.graphite": "石墨",
  "ap.skin.graphiteDesc": "极简黑白 · 深色，冷静的墨面与利落银边。",
  "ap.skin.harbor": "深海",
  "ap.skin.harborDesc": "冷调海蓝 · 深色，深海蓝层次与冰蓝高光。",
  "ap.skin.moss": "夜苔",
  "ap.skin.mossDesc": "自然苔绿 · 深色，林下绿底与柔和叶色。",
  "ap.skin.clay": "赤陶",
  "ap.skin.clayDesc": "温润砂陶 · 深色，陶土暖面与铜色轮廓。",
  "ap.skin.carbon": "紫晶",
  "ap.skin.carbonDesc": "个性紫晶 · 深色，深紫晶面与清晰紫光。",
  "ap.skin.paper": "纸白",
  "ap.skin.paperDesc": "极简黑白 · 浅色，干净纸面与克制灰阶。",
  "ap.skin.frost": "冰湾",
  "ap.skin.frostDesc": "冷调海蓝 · 浅色，冰白蓝面与清透细边。",
  "ap.skin.blush": "晨苔",
  "ap.skin.blushDesc": "自然苔绿 · 浅色，浅苔白面与清新绿影。",
  "ap.skin.cream": "砂岩",
  "ap.skin.creamDesc": "温润砂陶 · 浅色，砂岩白面与温暖陶色。",
  "ap.skin.lavender": "浅晶",
  "ap.skin.lavenderDesc": "个性紫晶 · 浅色，淡紫白面与轻盈晶边。",
  "ap.skin.hint": "缩略图用的是该皮肤本身的配色，所见即所得。",

  "ap.reset": "恢复默认外观",
  "ap.resetHint":
    "恢复纸白皮肤、浅色主题、紧凑布局、100% 缩放、无背景与自动配色。",

  "ap.palette.title": "配色",
  "ap.palette.desc":
    "界面主色可从背景图中自动提取，也可自行指定。复杂图片可能影响文字辨识，可调整背景图片的不透明度、模糊或压暗。",
  "ap.palette.auto": "跟随背景图",
  "ap.palette.skin": "使用皮肤配色",
  "ap.palette.skinHint": "随当前皮肤切换主色，可搭配任意壁纸。",
  "ap.palette.autoHint":
    "从背景图提取主色，据此推导整套界面配色。更换图片后自动更新；无背景图时使用默认配色。",
  "ap.palette.custom": "自定义主色",
  "ap.palette.customHint":
    "色板和十六进制输入框都能调整主色。输入后按回车或移开焦点，颜色会自动保存。",
  "ap.palette.current": "当前主色",
  "ap.palette.fromImage": "取自背景图",
  "ap.palette.fromDefault": "默认配色",
  "ap.palette.parseFailed": "无法识别该色值，请使用 #RRGGBB 格式。",

  "ap.bg.title": "自定义背景",
  "ap.bg.desc": "选择一张图片作为整个界面的背景。图片会复制一份到程序数据目录，原图之后移动或删除均不影响。",
  "ap.bg.pick": "选择图片",
  "ap.bg.change": "更换图片",
  "ap.bg.clear": "移除背景",
  "ap.bg.enable": "显示背景图",
  "ap.bg.none": "尚未选择图片",
  "ap.bg.disabledHint": "背景图已关闭，打开下方开关即可显示。",
  "ap.bg.hint": "支持 JPEG / PNG / WebP / GIF / BMP，单张不超过 32 MB。",
  "ap.bg.fit": "铺排方式",
  "ap.bg.fit.cover": "铺满裁切",
  "ap.bg.fit.contain": "完整显示",
  "ap.bg.fit.tile": "平铺",
  "ap.bg.fit.stretch": "拉伸",
  "ap.bg.position": "对齐位置",
  "ap.bg.position.center": "居中",
  "ap.bg.position.top": "靠上",
  "ap.bg.position.bottom": "靠下",
  "ap.bg.position.left": "靠左",
  "ap.bg.position.right": "靠右",
  "ap.bg.contentOpacity": "内容衬底浓度",
  "ap.bg.contentOpacityHint": "提高浓度可让内容卡片和设置区更清晰。",
  "ap.bg.group.image": "背景图本身",
  "ap.bg.opacity": "图片不透明度",
  "ap.bg.opacityHint":
    "控制整张壁纸的醒目程度；调至 0 时隐藏图片，仍保留已选择的文件。不会影响上方的原图预览。",
  "ap.bg.backdropBlur": "背景模糊",
  "ap.bg.backdropBlurHint":
    "调整整张壁纸的模糊强度，减弱图片对正文的干扰。不会影响上方的原图预览。",
  "ap.bg.dim": "壁纸遮罩",
  "ap.bg.dimHint": "浅色皮肤使用浅色遮罩，深色皮肤使用深色遮罩。",
  "ap.bg.resetLook": "恢复默认观感",
  "ap.bg.pickFailed": "选择图片失败：{detail}",
  "ap.bg.picked": "背景已更新",
  "ap.bg.loadFailed": "无法读取背景图（文件可能已被删除）。请重新选择。",


  "ap.check.title": "环境自检",
  "ap.check.desc": "检查配置目录、已启用远程来源的探活端点和本机 Java，不代表生成服务端所需的下载地址均可用。",
  "ap.check.waitPrevious": "正在逐项检查，下方暂显示上次结果。",
  "ap.check.wait": "正在逐项检查，请稍候。",
  "ap.check.resultLabel": "环境自检结果",
  "ap.check.rerun": "重新检查",
  "ap.check.never": "尚未检查",
  "ap.check.start": "开始检查",
  "ap.check.failedNotice":
    "有项目未通过。未通过的项不一定会阻止使用，但会使对应功能不可用或被削弱。",

  "ap.version.app": "程序版本",
  "ap.version.platform": "平台",
  "ap.version.license": "许可",

  "ap.hint": "外观调整会立即生效并保存，下次打开软件时自动恢复。列表统一使用紧凑行高，实际可见行数随窗口大小变化。窗口大小与位置也会记录。",

  /* ═══════════════ 首次引导 ═══════════════ */

  "wizard.title": "从分类模组开始",
  "wizard.subtitle": "选择整合包中的 mods 文件夹，再点击「开始分类」。程序只读取原件，不会修改它们。",
  "wizard.skip": "跳过引导",
  "wizard.start": "选择 mods 目录",
  "wizard.environment": "查看环境自检",
  "wizard.validating": "正在检查所选目录…",
  "wizard.pickFailed": "无法打开目录选择器，请重试。{detail}",

  /* ═══════════════ 拖放目录（第 20.3.1 节） ═══════════════ */

  "drop.title": "松开以选择这个目录",
  "drop.hint": "拖入 mods 目录或整合包根目录",
  "drop.notDir": "拖入的不是文件夹，无法用于扫描",
  "drop.picked": "已选择：{path}",

  /* ═══════════════ 关闭窗口前保存（第 P0 节） ═══════════════ */

  "close.saving": "正在保存设置…",
  "close.failedTitle": "设置未能保存",
  "close.failed":
    "设置保存失败：{detail}。现在关闭会丢失刚才的修改。可以重试，或不保存直接关闭。",
  "close.retry": "重新保存",
  "close.discard": "不保存，直接关闭",
  "close.buildConfirmTitle": "正在生成服务端",
  "close.buildConfirmMessage": "关闭前需要先取消生成，并等待 Java 进程和日志收尾。已生成内容会保留，可能尚不完整。是否取消生成并关闭？",
  "close.buildStopping": "正在停止生成并等待收尾…",
  "close.buildWaitMessage": "进程与日志尚未完成收尾，窗口会保持打开。",
  "close.buildStopFailed": "生成未能安全收尾",
  "close.buildStopTimeout": "停止生成后仍未完成收尾，窗口已保留。请查看任务状态和日志后重试。",
  "close.keepOpen": "保持窗口打开",
  "close.guardUnavailable": "窗口关闭保护暂不可用。系统暂时不能直接关闭窗口，请使用标题栏关闭。原因：{detail}",
  "close.scanBusy": "分类任务尚未结束，请完成或取消分类后再关闭。",
  "close.cancelBuildAndClose": "取消生成并关闭",
  "close.retryBuildStop": "重试收尾并关闭",

  /* ═══════════════ 进度与阶段 ═══════════════ */

  "stage.enumerating": "发现 {count} 个 jar",
  "stage.reading": "读取元数据 {done}/{total}　{current}",
  "stage.localVerdict": "本地判定 {done}/{total}",
  "stage.querying": "查询 {provider} {done}/{total}",
  "stage.onlineProgress": "联网结果已汇总 {done}/{total}",
  "stage.retrying": "重试 {attempt}/{max}　{current}",
  "stage.rechecking": "复筛待确认项 {done}/{total}",
  "stage.finished": "正在汇总分类结果",
  "stage.preparingScan": "正在检查目录与文件",
  "stage.finalizing": "正在核验并保存分类结果",
  "stage.copyingOutput": "分类已完成，正在复制副本",

  "bstage.precheck": "预检查：{message}",
  "bstage.resolveLoader": "准备加载器安装",
  "bstage.download": "正在下载安装器 · 已下载 {size}",
  "bstage.progress.download": "安装器下载进度",
  "bstage.progress.mods": "模组复制进度",
  "bstage.progress.configs": "配置复制进度",
  "bstage.phasePercent": "本阶段 {percent}%",
  "bstage.install": "安装服务端：{message}",
  "bstage.copyMods": "复制模组 {done}/{total}",
  "bstage.copyConfigs": "复制配置 {done}/{total}　{current}",
  "bstage.writeScripts": "生成启动脚本",
  "bstage.firstLaunch": "首次启动：{message}",
  "bstage.verifyLaunch": "验证启动：{message}",
  "bstage.packaging": "打包：{message}",
  "bstage.failed": "{stage}失败：{error}",

  /* ═══════════════ 语义标签 ═══════════════ */

  "side.both": "两端都需要",
  "side.bothAdvice": "需复制到服务端，缺失会导致联机异常",
  "side.client": "仅客户端",
  "side.optional": "服务端可选",
  "side.optionalAdvice": "服务端支持但不必安装。生成时默认保留；取消后，其他已选模组需要的硬依赖仍会保留。",
  "side.clientAdvice": "服务端无需装配，可移出",
  "side.unresolved": "待确认",
  "side.unresolvedAdvice": "尚未查清，建议人工确认后再处理",

  "conf.certain": "确定",
  "conf.verified": "平台明确",
  "conf.curated": "重点参考",
  "conf.probable": "较可信",
  "conf.hint": "推测",

  "loader.unknown": "未知",

  /* ═══════════════ 环境自检项（第 P1 节：标题不得写死站点名） ═══════════════ */


  /* ═══════════════ 时间 ═══════════════ */

  "time.justNow": "刚刚",
  "time.minutesAgo": "{count} 分钟前",
  "time.hoursAgo": "{count} 小时前",
  "time.daysAgo": "{count} 天前",
  "time.unknown": "之前",

  /* ═══════════════ 大小单位 ═══════════════ */

  "size.bytes": "{value} B",
  "size.kb": "{value} KB",
  "size.mb": "{value} MB",
  "size.gb": "{value} GB",
} as const;

/** 中文语言包的键名类型 */
export type ZhKey = keyof typeof zhCN;
