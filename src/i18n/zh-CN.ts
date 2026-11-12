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
  /* ═══════════════ 通用 ═══════════════ */

  "drop.oneDirectory": "请一次只拖入一个文件夹。",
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
  "common.unitCount": "个",
  "common.clearSearch": "清除搜索",
  "common.viewAll": "查看全部分类",
  "common.expand": "展开详情",
  "common.collapse": "收起详情",
  "common.openFolder": "打开所在文件夹",
  "common.more": "还有 {count} 条",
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
  "error.initRetryFailed": "重试仍未成功。请提供日志以便排查。",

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
  "notice.resultCleared": "已清空结果",
  "notice.resultClearFailed": "清空失败：{detail}，界面已保留原结果",
  "notice.summaryCopied": "已复制摘要",
  "notice.overrideSet": "已改判为「{side}」",
  "notice.overrideCleared": "已恢复为自动判定",
  "notice.overrideAutoUnavailable": "已撤销手动改判，但有 {count} 项缺少可恢复的自动结论，已改为待确认。请重新扫描这些模组。",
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
  "task.applyTitle": "复制",
  "task.scanning": "正在扫描 {done} / {total}",
  "task.percentValue": "{percent}%",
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
  "sidebar.version": "v{version}",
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
  "sidebar.openAppearance": "外观设置",
  "sidebar.status.scanned": "上次扫描 {count} 个",
  "sidebar.status.never": "暂无扫描记录",

  /* ═══════════════ 分类模块：工具栏 ═══════════════ */

  "classify.dirPlaceholder": "选择一个 mods 目录",
  "classify.startScan": "开始分类",
  "classify.stop": "停止",
  "classify.clearResult": "清空结果",
  "classify.preparing": "准备中…",
  "classify.stopping": "正在停止…",
  "classify.done": "完成，共 {count} 个",
  "classify.stopped": "已停止，共处理 {count} 个",
  "classify.restoredHint":
    "显示的是上次扫描的结果（{when}）。目录或模组有改动时点「开始分类」重新扫。",
  "classify.goSettings": "去设置",

  /* ── 页面级标题（第 18.2 节第 4 点：标题 + 副标题） ── */

  "classify.title": "分类模组",
  "classify.subtitle.idle": "判断每个模组该装在哪边",
  "classify.subtitle.scanning": "正在扫描 {done} / {total}",

  /* ═══════════════ 分类模块：二级标签 ═══════════════ */

  "classify.tab.results": "分类结果",
  "classify.tab.logs": "分类日志",
  "classify.tab.output": "复制到目录",
  "classify.tab.about": "判定说明",

  /* ═══════════════ 分类模块：结果页 ═══════════════ */

  "results.empty.title": "先选一个 mods 目录",
  "results.empty.desc":
    "在上方选择整合包的 mods 目录，然后点「开始分类」。程序不会改动原目录里的任何文件。",

  "results.status.scanning": "分类中 · 已读取 {total} 个",
  "results.status.complete": "分类完成 · {total} 个 · {seconds} 秒",
  "results.status.restored": "上次结果 · {total} 个 · {seconds} 秒",
  "results.status.cancelled": "已停止 · {total} 个 · {seconds} 秒",
  "results.status.review": "{count} 个需检查",

  "results.stat.unresolved": "待确认",

  "results.export": "导出报告",
  "results.exportTitle": "选择导出格式",
  "results.exportCsv": "CSV",
  "results.exportCsvHint": "可用表格软件打开",
  "results.exportJson": "JSON",
  "results.exportJsonHint": "含完整证据链",
  "results.exportSummary": "摘要 TXT",
  "results.exportSummaryHint": "纯文本，便于分享",
  "results.exportHtml": "HTML",
  "results.exportHtmlHint": "可在浏览器中打开",
  "results.exportMarkdown": "Markdown",
  "results.exportMarkdownHint": "适用于论坛与文档",
  "results.exportPickDir": "选择目录并导出",
  "results.exported": "已导出 {count} 个文件：",
  "results.exportNeedDesktop": "导出需要在桌面版中使用。",
  "results.exportNeedFormat": "请至少选择一种报告格式。",


  /* ── 异常汇总条（第 6.1 节：把孤立徽章改成可点击的汇总条） ── */

  "results.check.title": "需要检查：{parts}",
  "results.check.partUnresolved": "{count} 个待确认",
  "results.check.partContested": "{count} 个来源有分歧",
  "results.check.partDamaged": "{count} 个文件无法读取",
  "results.check.partDependency": "{count} 个依赖关系需要核对",
  "results.check.only": "只看需要检查",
  "results.check.clear": "显示全部",


  "results.complete.gotoBuild": "生成服务端",

  /* ── 搜索与可见数量（第 P2 节：搜索提示与叠加关系） ── */

  "results.visibleCount": "当前显示 {shown} / {total}",
  /**
   * 可见数量：**筛选与搜索是叠加关系**，但要分开说。
   *
   * 曾经只有一条「已叠加「X」筛选与搜索词」，纯点筛选（没输任何字）时
   * 也会显示「与搜索词」，用户会以为有个没清掉的搜索词在生效。
   * 这是 results-page 在实机点验时发现的——文案与事实不符，属于
   * 文档第 11 节点名要避免的那类误导。现在按实际情况分三条。
   */
  "results.visibleCountFilterOnly": "当前显示 {shown} / {total}（已叠加「{filter}」筛选）",
  "results.visibleCountSearchOnly": "当前显示 {shown} / {total}（已叠加搜索词）",
  "results.visibleCountFiltered":
    "当前显示 {shown} / {total}（已叠加「{filter}」筛选与搜索词）",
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
  "table.searchPlaceholder": "搜索文件名、模组 ID 或判定依据",
  "table.searchHint": "不区分大小写。搜索与分类筛选是叠加关系。",

  "table.col.mod": "模组",
  "table.col.verdict": "分类",
  "table.col.loader": "加载器",
  "table.col.reason": "判定依据",
  "table.col.source": "来源",
  "table.col.expand": "展开",

  "table.badge.manual": "手动",
  "table.contestedTitle": "来源之间存在分歧",
  "table.dependencyWarning": "依赖关系需要核对",
  "table.unreadable": "文件无法读取",
  "table.noConclusion": "所有来源都没有给出结论",

  /* ═══════════════ 分类模块：详情面板 ═══════════════ */

  "detail.close": "关闭详情",
  "detail.override": "改判",
  "detail.overrideHint": "改判按模组 ID 记住，下次扫描不再联网查这一个。",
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

  "conf.certainHint": "数据源明确声明，或多个来源结论一致",
  "conf.probableHint": "单一来源声明，或名称高度匹配",
  "conf.hintHint": "名称模糊匹配或间接推断，可信度最低",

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
  "detail.manualProvider": "手动判定",
  "detail.manualRationaleList": "已在结果表中指定该分类",
  "detail.manualRationale": "已为这个模组指定分类",
  "detail.autoVerdictUnavailable": "已撤销手动改判，但本轮没有保留自动结论。请重新扫描后再确认分类。",

  /* ═══════════════ 分类模块：落地页 ═══════════════ */

  "output.empty.title": "暂无分类结果",
  "output.empty.desc":
    "请先在「分类结果」页完成一次扫描，再回到这里把结果复制到三个目录。",

  "output.safetyNotice":
    "只复制，不移动、不删除。原 mods 目录中的 jar 会完整保留，三个目标目录中是它们的副本。",

  "output.section.where": "复制到哪",
  "output.section.whereDesc":
    "三个目录的位置可在设置中修改。默认放在 mods 内部，避免污染整合包根目录。",

  "output.mode.subdir": "放在 mods 里面（推荐）",
  "output.mode.subdirHint":
    "mods/服务端/、mods/客户端/、mods/待确认/。Minecraft 只加载 mods 顶层的 jar，不会误读子目录。",
  "output.mode.sibling": "放在 mods 旁边",
  "output.mode.siblingHint":
    "整合包根目录下的 服务端/、客户端/、待确认/。适合需要直接看到三个目录的场景。",

  "output.overwrite": "目标已存在同名文件时覆盖",
  "output.overwriteHint":
    "默认不覆盖。跳过是可预期的结果，界面会显示「跳过 N 个」；覆盖则可能无声替换已有文件。",

  "output.section.run": "预览与执行",
  "output.preview": "预览",
  "output.apply": "开始复制",
  "output.applyNeedPreview": "请先预览一次，确认要复制的内容",
  "output.fileSummary": "{count} 个文件 · {size}",
  "output.conflictCount": "（{count} 个已存在）",
  "output.needDesktop": "文件复制需要在桌面版中执行。",

  "output.section.result": "执行结果",
  "output.copied": "已复制 {count}",
  "output.skipped": "跳过 {count}",
  "output.failed": "失败 {count}",
  "output.totalSize": "共 {size}",
  "output.interrupted": "已中断",
  "output.skippedHint":
    "跳过的文件在目标目录中已存在。如需覆盖，请启用上方「允许覆盖」后重新执行。",

  "output.col.file": "文件",
  "output.col.target": "目标",
  "output.col.size": "大小",
  "output.openServerDir": "打开服务端目录",
  "output.openPendingDir": "打开待确认目录",
  "output.unsetWillDerive": "（未设置，将按模式推导）",
  "output.mode.overridden":
    "手动填写的目录优先于模式，切换模式只影响尚未设置的目录。如需全部按模式生成，请在 设置 → 路径 中点击「恢复默认」。",

  /* ═══════════════ 分类模块：判定说明页 ═══════════════ */

  "about.description":
    "判断 Minecraft 模组在服务端是否必需，据此把整合包的 mods 目录拆分为「服务端需要」与「仅客户端」两类。设计目标不是全自动，而是每个结论都能追溯到依据。",

  "about.flow.title": "判定流程",
  "about.flow.1.title": "读取元数据",
  "about.flow.1.desc":
    "打开 jar，按加载器格式依次尝试 fabric.mod.json、quilt.mod.json、neoforge.mods.toml、mods.toml、mcmod.info。均不存在时退回文件名推断，并将加载器标记为未知。",
  "about.flow.2.title": "本地判定",
  "about.flow.2.desc":
    "只采信作者显式声明、且直接表达「本模组属于哪一侧」的字段：clientSideOnly、全部平台依赖是否均为 CLIENT、environment、displayTest、入口点形状。此步骤不联网，能定论则不再继续。注意依赖块中单条 side=BOTH 不构成依据，它描述的是被依赖方需要位于哪一侧。",
  "about.flow.3.title": "联网核对",
  "about.flow.3.desc":
    "本地无法定论的，按顺序查询已启用的数据源。每个来源产出的都是「证据」，而非结论。命中缓存时不会发出请求。",
  "about.flow.4.title": "证据裁决",
  "about.flow.4.desc":
    "汇总全部证据进行裁决，并保留相反证据。来源之间存在矛盾时会明确标出，而不是任选其一。",
  "about.flow.5.title": "人工确认",
  "about.flow.5.desc":
    "仍无定论的归为「待确认」，不做猜测。可在详情面板直接改判，改判按模组 ID 持久保存。",

  "about.threeClasses.title": "为什么分为三类而非两类",
  "about.threeClasses.p1":
    "因为误判代价不对称。把一个服务端必需的模组判为「仅客户端」，服务端会因缺少注册内容而启动失败；反之只是多装一个用不上的模组，占用几百 KB。",
  "about.threeClasses.p2":
    "因此程序在无法确定时一律归入「待确认」交由人工判断，且裁决时偏向保守——存在明确的服务端证据即予采信。",

  "about.config.title": "当前生效的判定条件",
  "about.config.sources": "数据源",
  "about.config.retries": "失败重试",
  "about.config.retriesValue": "{count} 次",
  "about.config.recheck": "复筛",
  "about.config.on": "开启",
  "about.config.off": "关闭",
  "about.config.overrides": "改判记录",
  "about.config.overridesValue": "{count} 条",
  "about.config.cache": "本地缓存",
  "about.config.cacheValue": "按设定天数保存（最长 90 天），命中时不发请求",
  "about.config.noSource": "（未启用）",

  "about.data.title": "关于数据来源",
  "about.data.network":
    "联网查询只访问你在设置中启用的站点。需要人工通过验证码、或依赖代理的站点默认关闭，避免在未经许可的情况下访问。",
  "about.data.cache":
    "查询结果会缓存到本地，同一模组再次扫描时不再联网。这也是调整并发数或更换输出目录不会使上一轮扫描失效的原因。",

  "about.license.title": "许可",
  "about.license.desc":
    "本项目以 MIT 许可发布。判定数据由各站点提供，使用前请遵守对应站点的服务条款。",

  /* ═══════════════ 生成服务端模块 ═══════════════ */

  "build.workspace.directoryLabel": "客户端实例目录",
  "build.workspace.browse": "浏览目录",
  "build.workspace.next": "下一步：{step}",
  "build.workspace.back": "上一步",
  "build.workspace.awaitInstance": "请先选择并读取客户端实例",
  "build.workspace.helpTitle": "实例目录说明",
  "build.workspace.safeHint": "扫描只读取原始文件；生成服务端使用单独的输出目录，不会修改原实例。",
  "build.workspace.sourceHint": "请先使用 Minecraft 启动器安装整合包，再选择已安装的客户端实例目录。",
  "build.workspace.stepHint": "完成当前步骤后继续，可返回已完成步骤修改。",
  "build.workspace.currentStep": "当前步骤",
  "build.dirPlaceholder": "选择客户端实例目录（含 mods 的那个）",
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
    "两端都需要 {both} 个 · 仅客户端 {client} 个 · 待确认 {unresolved} 个",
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
  "build.summary.instance":
    "{loader} · Minecraft {version} · {mods} 个模组",
  "build.summary.java": "Java {major} · {path}",
  "build.summary.dirs": "已勾选 {count} 个目录",
  "build.summary.out": "{dir}",

  /* ── 实例切换提示（第 7.2 节） ── */

  "build.switched.title": "已切换客户端实例",
  "build.switched.detail":
    "之前的 Java 与复制目录选择已重新检查。输出目录沿用上次的位置。",
  "build.reusedOutDir": "沿用上次输出目录",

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
  "build.loaderBlocked.action": "无法生成服务端",

  "build.kv.dir": "目录",
  "build.kv.loader": "加载器",
  "build.kv.gameVersion": "游戏版本",
  "build.kv.modCount": "模组数量",
  "build.kv.modCountValue": "{count} 个 jar",
  "build.kv.requiredJava": "需要 Java",
  "build.javaFromVersion": "按游戏版本推断",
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
    "下一步：安装 64 位 JDK（Minecraft 1.20.5 及以上需要 21，1.18–1.20.4 需要 17），然后点击「重新扫描」，或直接手动指定 java.exe。",

  "build.section.dirsDesc": "仅列出实际存在的目录。标记为「推荐」的默认勾选。",
  "build.recommended": "推荐",
  "build.dirStat": "{count} 个文件 · {size}",
  "build.modsNotNeeded":
    "mods 目录无需勾选。程序会依据分类结果，只复制判定为「两端都需要」的模组。",
  "build.dirs.modsHandled": "由模组分类处理",
  "build.dirs.usuallyNotNeeded": "通常无需上传，请按需选择",
  "build.dirs.selectAll": "全选",
  "build.dirs.clearAll": "全部不选",
  "build.dirs.total": "当前预计复制 {count} 个文件 · {size}",
  "build.dirs.selected": "已选 {selected} / {total} 个目录",

  "build.section.outDesc": "服务端将生成在此处。目录不存在时会自动创建。",
  "build.outPlaceholder": "选择或输入输出目录",
  "build.zipAfter": "同时生成 zip",
  "build.zipAfterHint": "额外输出一份压缩包，便于分发",
  "build.zipOnly": "只输出 ZIP",
  "build.zipOnlyHint": "在临时目录生成并打包，ZIP 写入所选空目录；成功后清理临时目录，不修改已有服务端目录。",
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
    "启动验证会实际启动一次服务端，通常需要 1–2 分钟。前置条件：已同意 EULA、Java 版本符合要求、网络可访问加载器下载地址。",
  "build.verifyNeedEula": "启动验证需要先同意 EULA",
  "build.checkLaunch": "开服检测",
  "build.checkLaunchHint":
    "实际运行一次服务端，用于检测「模组缺失」「模组冲突」「Java 版本不匹配」「内存不足」等问题。失败时会展示完整诊断页，列出关键报错行与完整日志，可直接复制用于排查。需要先同意 EULA。",
  "build.optionOrderHint":
    "四个开关按风险递增排列：打包只额外生成一个文件，同意 EULA 会写入 eula=true，启动验证与开服检测会实际运行一次服务端。",

  /* ── 开服检测失败诊断页 ── */
  "diag.title": "开服检测未通过",
  "diag.subtitle": "服务端目录已生成完毕，但本次实际启动未能成功。",
  "diag.kind": "判定原因",
  "diag.summary": "发生了什么",
  "diag.mods": "日志中提及的模组",
  "diag.highlights": "关键报错行",
  "diag.noHighlights": "日志中未发现明显的报错行，请查看下方完整日志。",
  "diag.fullLog": "完整日志",
  "diag.copyAll": "复制诊断报告",
  "diag.copyLog": "复制日志全文",
  "diag.copied": "已复制",
  "diag.copyHint":
    "复制后可提供给他人员排查，附注「这是 Minecraft 服务端启动失败日志」。",
  "diag.openLog": "打开日志文件",
  "diag.dismiss": "关闭",

  "build.start": "开始生成",
  "build.needJava": "还需选择 Java",
  "build.needOutDir": "还需指定输出位置",
  "build.building": "正在生成…",

  /* ── 完成区（第 7.6 节：结果置顶 + 自动可见） ── */

  "build.section.done": "生成完成",
  "build.doneTitle": "服务端已生成",
  "build.doneSubtitle": "结果位于页面顶部，无需向下滚动查找。",
  "build.kv.outDir": "输出目录",
  "build.kv.copiedMods": "复制的模组",
  "build.kv.copiedConfigs": "复制的配置",
  "build.kv.launchVerified": "启动验证",
  "build.launchVerifiedYes": "已通过",
  "build.launchVerifiedSkipped": "没有开启验证",
  "build.launchVerifiedFailed": "验证失败",
  "build.kv.launchLog": "验证日志",
  "build.kv.zip": "压缩包",
  "build.copiedModsValue": "{count} 个",
  "build.copiedConfigsValue": "{count} 个文件",
  "build.openDir": "打开服务端目录",
  "build.openZip": "打开 zip",
  "build.openLaunchLog": "打开启动日志",
  "build.doneHint": "结果位于页面顶部。可重新选择任一项再次生成。",

  /* ═══════════════ 设置模块 ═══════════════ */

  "settings.title": "设置",
  "settings.tab.sources": "数据源",
  "settings.tab.scan": "扫描行为",
  "settings.tab.overrides": "改判记录",
  "settings.tab.about": "关于",
  "settings.tab.paths": "常规设置",
  "settings.tab.appearance": "外观",

  /* ── 设置分区导航（左侧栏）──
     设置页的分区导航已经搬到左侧栏：进入设置模块后，侧栏从「三个模块」
     切换成「七个分区 + 返回入口」。顶部标签栏因此整条去掉，
     纵向空间全部留给表单控件。

     ⚠ `settings.nav.search` 是侧栏里的搜索框占位文案。设置项一共七个，
     看起来不需要搜索——但它是给「记得有个开关，忘了在哪一页」的场景用的，
     搜的是**分区名 + 每页的一句话说明**，不是设置项本身。 */
  "settings.nav.search": "搜索设置…",
  "settings.nav.searchEmpty": "没有匹配的分区",
  "settings.nav.back": "返回",
  "settings.nav.backHint": "回到上一次的模块",

  /* ── 设置分区的一句话说明（侧栏搜索匹配用）──
     与 `settings.tab.*` 分开：标签名要短（侧栏一行放得下），
     这句要长（能覆盖用户记得的关键词）。
     搜索同时匹配两者，所以「缓存」「规则」「Java」这类词都能命中。 */
  "settings.desc.sources": "麦块、Modrinth、MC百科、CurseForge 的启停与查询顺序",
  "settings.desc.scan": "重试次数、缓存有效期、复筛待确认项",
  "settings.desc.overrides": "手工改判记录与备注，可逐条撤销",
  "settings.desc.about": "程序版本、作者、仓库链接与更新检测",
  "settings.desc.paths": "环境自检、Java、目录路径与程序数据管理",
  "settings.desc.appearance": "皮肤、玻璃材质、背景图与配色",

  /* ── 设置分组（第 8.1 节：按用户任务分组） ── */

  "settings.group.ui": "界面",
  "settings.groupHint.scan": "数据源、扫描行为与改判记录决定扫描结果怎么来的。",
  "settings.groupHint.ui": "外观只影响显示，不改变任何判定结果。",

  /* ── 设置：数据源 ── */

  "src.title": "数据源",
  "src.desc":
    "程序会查询已启用的来源，并将各来源的证据汇总裁决。查询顺序影响请求顺序与耗时，但不会因前一个来源已给出结论而跳过后面的来源。",
  "src.reading": "正在读取配置…",
  "src.priority": "查询顺序 {order}",
  "src.enabled": "已启用",
  "src.noNotes": "无补充说明",
  "src.enableLabel": "启用 {name}",
  "src.concurrency": "{name} 并发数",
  "src.concurrencyShort": "并发",
  "src.concurrencyInvalid": "请输入 1 至 12 的整数。",
  "src.concurrencyHint": "每个来源的同时请求上限。实际请求还受最小请求间隔和全局在途上限影响，修改通常在下次扫描生效。",
  "src.defaultOn": "默认启用",
  "src.defaultOff": "默认关闭",
  "src.needProxy": "可能需要代理",
  "src.mayCaptcha": "可能遇到验证码",
  "src.note.minekuai":
    "公开 REST 接口，直接返回结构化的服务端需求字段。带中文标题与描述，国内模组识别率较好。",
  "src.note.modrinth":
    "官方公开 API，字段规范，准确度高。英文模组覆盖良好，中文模组命中率一般。",
  "src.note.mcmod":
    "页面上的「运行环境」字段直接标明客户端与服务端各自是否需要，是判断「服务端能否安装」最直接的依据，因此默认启用。站点有反爬保护，可能要求人工通过验证码，速度较慢。",
  "src.note.curseforge":
    "收录最全，旧版本模组仅此处可查。但网页结构复杂、响应较慢，国内通常需要代理。",
  "src.noneEnabled":
    "未启用任何数据源。程序将仅使用本地元数据判断，可判定的比例很低，大部分模组会归入「待确认」。",
  "src.safetyNotice":
    "默认启用三个来源。MC百科虽然可能要求人工通过验证码，但其「运行环境」字段是判断服务端需求的唯一直接依据，因此默认开启；依赖代理的 CurseForge 默认关闭。",

  /* ── 分类过程日志 ── */

  "log.title": "分类日志",
  "log.desc": "这次分类里每个模组发生了什么：读到什么、发过哪些查询词、各来源怎么回答。搜不到时看这里。",
  "log.filter.problems": "只看问题（{count}）",
  "log.filter.all": "全部（{count}）",
  "log.searchPlaceholder": "按模组名或内容搜索",
  "log.export": "导出",
  "log.pickDir": "选择日志导出目录",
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
  "program.openReleases": "打开发布页面",
  "program.notChecked": "尚未检查更新。",
  "program.available": "发现新版本 v{latest}，当前为 v{current}。请在发布页面查看说明并下载。",
  "program.current": "当前为 v{current}，公开正式版为 v{latest}，未发现更高版本。",
  "build.steps.viewing": "正在查看",
  "build.steps.pending": "未开始",
  "build.steps.keyboardHint": "方向键移动焦点，Enter 或空格打开步骤。",
  "scan.controls.selected": "已选",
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
  "results.scanWarnings": "扫描已完成，但有以下警告",
  "error.loggingUnavailable": "日志文件不可用：{detail}",
  "scan.cache.days": "{count} 天",
  "scan.cache.hint":
    "按设定天数保存，到期后重新联网。上限 90 天，避免缓存无限增长。",
  "scan.cache.usage": "当前占用",
  "scan.cache.usageValue": "{entries} 个条目 · {size}",
  "scan.cache.location": "缓存位置",
  "scan.cache.clear": "清空缓存",
  "scan.cache.clearing": "正在清空…",
  "scan.cache.clearedReport": "已清理 {entries} 条内存记录和 {files} 个磁盘缓存文件（{size}）",
  "scan.cache.clearConfirmTitle": "确认清空缓存？",
  "scan.cache.clearConfirmBody":
    "清空后下次扫描将重新联网，模组较多时可能多花几分钟。仅删除 cache 目录中的内容，不会影响配置与上次扫描结果。",
  "scan.cache.clearConfirmYes": "确认清空",
  "scan.cache.busy": "扫描进行中，请结束后再清空缓存",
  "scan.cache.empty": "（暂无缓存文件）",
  "scan.cache.openDir": "打开缓存目录",

  "build.packDropHint": "请先使用其他 Minecraft 启动器安装整合包，再选择已安装的客户端实例目录。本程序不会读取或导入拖入的文件。",
  "scan.dropzone.label": "允许把文件夹拖进窗口",
  "scan.dropzone.hint":
    "拖入 mods 目录或整合包根目录后，程序会自动识别并开始扫描。关闭后拖放不会有任何响应。",
  "scan.clientList.label": "内置客户端模组名单",
  "scan.clientList.hint":
    "按模组 ID 与名称快速识别「可能仅在客户端使用」的模组。它只提供一条推测提示，不改变分类结论——结论仍由元数据与联网结果决定。关闭后完全不使用这份名单。",
  "scan.clientList.stats": "当前 {active} 条有效，{excepted} 条已标为例外",
  "scan.clientList.loading": "正在读取名单…",
  "scan.clientList.unavailable":
    "无法读取名单（{detail}）。开关仍可使用，只是看不到条目数。下一步：点击「恢复内置名单」重新生成。",
  "scan.clientList.reset": "恢复内置名单",
  "scan.clientList.resetDone": "已恢复内置名单（学习记录与例外均已清除）",

  /* ── 数据位置提示（首次启动弹一次） ── */

  "dataLoc.title": "数据存储位置",
  "dataLoc.intro":
    "本程序为便携版：所有数据都保存在程序旁的 data 文件夹中，不写入系统目录。拷贝 exe 与 data 即完成完整迁移。",
  "dataLoc.dataDir": "数据目录",
  "dataLoc.openDir": "打开这个目录",
  "dataLoc.sizeExisting": "已占用 {n}",
  "dataLoc.firstRun": "首次运行，目录已创建",
  "dataLoc.hasData": "该目录中已有：",
  "dataLoc.unknownTitle": "目录中包含非本程序创建的内容",
  "dataLoc.unknownBody":
    "以下项目不是本程序创建的。如不需要，可直接移走——程序不会修改它们。",
  "dataLoc.siblingTitle": "程序所在目录的其他内容",
  "dataLoc.siblingBody": "exe 所在目录：{dir}",
  "dataLoc.siblingEmpty": "只有程序本身。",
  "dataLoc.siblingMore": "…还有更多（仅列出前 20 个）",
  "dataLoc.isDir": "文件夹",
  "dataLoc.portableHint":
    "若将 exe 放入 C:\\Program Files 等系统目录，程序会因缺少写入权限而无法启动。此时将 exe 移到桌面或任意磁盘目录即可。",
  "dataLoc.onlyOnce": "此提示只显示一次，之后可在设置中查看",
  "dataLoc.gotIt": "知道了",

  /* ── 设置：判定规则（第 20.2.2 节，只读） ── */

  "rules.title": "判定规则",
  "rules.desc":
    "按顺序求值，第一条匹配的规则生效。本地判定在联网查询之前执行，可定论的模组不会发出请求。",
  "rules.col.order": "序号",
  "rules.col.id": "规则",
  "rules.col.condition": "触发条件",
  "rules.col.verdict": "结论",
  "rules.readonly": "本页只读。规则是程序内置的判定链，修改它等同于修改判定语义。",
  "rules.why.main": "为什么「只有 main 入口」归为待确认而非仅客户端",
  "rules.why.mainBody":
    "许多纯客户端优化模组只声明 main 入口，但不少服务端必需的模组同样只声明 main。仅凭入口点判断会把后者误判为仅客户端，代价是服务端启动失败。",
  "rules.why.fallback": "为什么兜底规则始终给出「待确认」",
  "rules.why.fallbackBody":
    "兜底规则不做猜测。无法确定时交由人工判断，这是本工具的核心原则。",
  "rules.hints.title": "仅客户端入口词表",
  "rules.hints.body":
    "以下是当前生效的词表，用于识别「仅客户端入口」：命中后置信度降为「较可信」，仍允许联网结果推翻。",
  "rules.hints.empty": "（词表为空）",
  "rules.loadFailed": "读取判定规则失败：{detail}",
  "rules.count": "共 {count} 条规则",

  /* ── 设置：改判记录 ── */

  "ov.empty.title": "暂无改判记录",
  "ov.empty.desc":
    "在分类结果的详情面板中，可将某个模组手动指定为三类之一。改判会按模组 ID 持久保存，下次扫描不再联网查询该模组。",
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

  "srv.jvm.title": "JVM 内存",
  "srv.jvm.desc":
    "这些值会写入启动脚本。实际取值取决于你的整合包与机器内存。",
  "srv.jvm.xms": "初始堆（Xms）",
  "srv.jvm.xmx": "最大堆（Xmx）",
  "srv.jvm.hint":
    "经验值：初始堆与最大堆设为相同值，避免运行中扩容造成的卡顿。大型整合包每 100 个模组约需 2–3 GB。",

  "srv.gc.title": "GC 调优预设",
  "srv.gc.previewTail": "…共 25 项",
  "srv.gc.desc":
    "Minecraft 服务端的对象分配模式较为特殊：大量短命对象配合周期性的区块加载尖峰。这组参数针对该模式调整。",
  "srv.gc.label": "使用 G1GC 与优化参数",
  "srv.gc.hint": "关闭后仅写入 -Xms/-Xmx。仍可在下方追加自定义参数。",

  "srv.extra.title": "追加 JVM 参数",
  "srv.extra.desc": "每行一个，会加在预设参数之后。",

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
  "build.world.error": "读取存档失败：{detail}。可不选择并继续。",
  "build.world.hint": "只复制所选存档，不会移动或修改客户端原存档。请先关闭游戏，避免复制期间存档变化；若输出目录中已存在 World，将停止生成以避免覆盖。",
  "paths.clientRoot": "客户端实例",
  "paths.exportDir": "导出报告",
  "paths.buildDir": "服务端输出",
  "paths.neverUsed": "（未使用过）",
  "paths.clearOne": "清除这条记录",

  "paths.output.title": "分类复制位置",
  "paths.output.desc":
    "留空表示按当前模式自动推导。如需放到其他磁盘，请填写绝对路径。",
  "paths.restoreDefault": "恢复默认",
  "paths.server": "服务端",
  "paths.client": "客户端",
  "paths.pending": "待确认",
  "paths.serverPlaceholder": "mods/服务端",
  "paths.clientPlaceholder": "mods/客户端",
  "paths.pendingPlaceholder": "mods/待确认",
  "paths.currentMode": "当前模式：{mode}。模式在「复制到目录」页切换。",
  "paths.modeSubdir": "放在 mods 里面",
  "paths.modeSibling": "放在 mods 旁边",

  "paths.data.title": "程序数据",
  "paths.data.desc":
    "配置、缓存、日志、背景图与整合包实例都保存在这里。本程序为便携版：目录位于程序旁的 data 中，不写入系统目录，拷贝 exe 与 data 即完成完整迁移。",
  "paths.openFolder": "打开文件夹",
  "paths.unknownDir": "（未知）",
  "paths.fileConfig": "：全部设置与改判记录",
  "paths.fileResult": "：上次扫描结果",
  "paths.fileCache": "：联网查询缓存，可随时删除",
  "paths.warn":
    "删除 config.json 会使所有设置与改判记录恢复默认。仅删除 cache/ 是安全的，只会让下次扫描重新联网。",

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
  "ap.layout.hint": "紧凑布局使用较小字号、按钮和留白，不压缩整张界面。切换布局会恢复 100% 渲染，以尽量保持文字清晰。",
  "ap.scale.failed": "界面大小调整失败：{detail}。请重试或重新启动程序。",
  "ap.skin.title": "皮肤",
  "ap.skin.darkGroup": "黑色系",
  "ap.skin.lightGroup": "白色系",
  "ap.skin.desc": "五个系列，各有深浅两款。切换表面、边缘与高光，不改变玻璃材质、轻量模式或壁纸设置。",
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

  "ap.material.title": "玻璃材质",
  "ap.material.desc": "选择玻璃的边缘与高光质感；图片和卡片的不透明度可在下方分别调整。",
  "ap.material.frosted": "毛玻璃",
  "ap.material.frostedDesc": "细腻均匀的磨砂与柔和亮边。",
  "ap.material.liquid": "液态玻璃",
  "ap.material.liquidDesc": "导航与按钮组局部折射，正文和表格保持清晰。",
  "ap.material.hint": "有背景图时更容易观察边缘与高光。液态折射仅作用于导航和顶部按钮组；不支持时自动保留静态高光。",
  "ap.lightweight.title": "轻量模式",
  "ap.lightweight.hint": "保留壁纸与透明度，暂停背景模糊和局部折射。玻璃材质与模糊参数会保留，关闭后恢复。",
  "ap.lightweight.active": "轻量模式已开启：壁纸与透明度保留，模糊和折射暂不绘制。",
  "ap.lightweight.lifecycle": "窗口隐藏或最小化时暂停视觉动画；分类、下载、生成与日志继续运行。拖动窗口不降低效果。",

  "ap.glass.off": "关闭玻璃（纯色界面）",
  "ap.glass.offHint": "当前为不透明纯色：壁纸被完全遮住，不做背景模糊。材质选择已保留，关闭此开关即恢复。",

  "ap.reset": "恢复默认外观",
  "ap.resetHint":
    "将皮肤、主题、材质、背景与配色恢复为默认：纸白 + 浅色 + 毛玻璃 + 无背景 + 自动配色，并关闭轻量模式。",

  "ap.palette.title": "配色",
  "ap.palette.desc":
    "界面主色可从背景图中自动提取，也可自行指定。复杂图片可能影响文字辨识，可调整背景和卡片的不透明度。",
  "ap.palette.auto": "跟随背景图",
  "ap.palette.autoHint":
    "从背景图提取主色，据此推导整套界面配色。更换图片后自动更新；无背景图时使用默认配色。",
  "ap.palette.custom": "自定义主色",
  "ap.palette.customHint":
    "指定一个颜色作为界面主色：按钮、选中态、图标都会随之变化。色相由你决定，明度会自动校正到可读范围。",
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
  "ap.bg.glassDisabledHint": "纯色界面会隐藏背景图；关闭「关闭玻璃」开关后可显示，图片和设置会保留。",
  "ap.bg.hint": "支持 JPEG / PNG / WebP / GIF / BMP，单张不超过 32 MB。",
  "ap.bg.fit": "铺排方式",
  "ap.bg.fit.cover": "铺满裁切",
  "ap.bg.fit.contain": "完整显示",
  "ap.bg.fit.tile": "平铺",
  "ap.bg.fit.stretch": "拉伸",
  "ap.bg.group.image": "背景图本身",
  "ap.bg.group.surface": "界面表面",
  "ap.bg.opacity": "图片不透明度",
  "ap.bg.opacityHint":
    "整张壁纸的浓度，调至 0 等同于关闭背景图（界面回落到纯色）。它与下方的「卡片透明度」是两项独立设置：该项控制壁纸的醒目程度，后者控制卡片的实心程度。",
  "ap.bg.backdropBlur": "背景模糊",
  "ap.bg.backdropBlurHint":
    "模糊整张背景图，与下方的「玻璃模糊」叠加；两项都设为 0 时背景图清晰。",
  "ap.bg.dim": "压暗",
  "ap.bg.dimHint": "在壁纸上叠加随主题变化的渐变遮罩；调高可减弱图片对文字的干扰。",
  "ap.bg.cardOpacity": "卡片不透明度",
  "ap.bg.cardOpacityHint":
    "控制数据卡片的底色浓度；调高更实，调低更透。侧栏与顶栏保持通透，不重复叠加底色。默认 62%，最低按 12% 生效。",
  "ap.bg.blur": "玻璃模糊",
  "ap.bg.blurHint":
    "调节玻璃观感的模糊强度（0–20px）；目前作用于整张背景，与「背景模糊」叠加。调到 0 可关闭玻璃模糊。",
  "ap.bg.resetLook": "恢复默认观感",
  "ap.bg.pickFailed": "选择图片失败：{detail}",
  "ap.bg.picked": "背景已更新",
  "ap.bg.loadFailed": "无法读取背景图（文件可能已被删除）。请重新选择。",


  "ap.check.title": "环境自检",
  "ap.check.desc": "检查配置目录、数据源、网络与 Java 是否就绪。",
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

  "wizard.title": "开始之前",
  "wizard.subtitle": "三步即可把整合包拆分为服务端与客户端",
  "wizard.skip": "跳过引导",
  "wizard.step1.title": "选择一个 mods 目录",
  "wizard.step1.desc":
    "即整合包中存放 jar 的文件夹。程序只读，不会修改原目录中的任何文件。",
  "wizard.step2.title": "点击「开始分类」",
  "wizard.step2.desc":
    "程序先读取每个 jar 自身声明的信息，可定论的直接给出结果，其余再联网核对。",
  "wizard.step3.title": "处理待确认项",
  "wizard.step3.desc":
    "无法确定的模组会单独列出。展开详情可查看依据，也可直接手动指定分类。",

  "wizard.checkPrompt": "先检查环境是否就绪？",
  "wizard.checkButton": "检查环境",
  "wizard.checking": "正在检查…",
  "wizard.checkFailed": "有 {count} 项未通过。不影响先行试用，但对应功能可能无法正常使用。",
  "wizard.later": "以后再说",
  "wizard.start": "选择目录并开始",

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

  /* ═══════════════ 进度与阶段 ═══════════════ */

  "stage.enumerating": "发现 {count} 个 jar",
  "stage.reading": "读取元数据 {done}/{total}　{current}",
  "stage.localVerdict": "本地判定 {done}/{total}",
  "stage.querying": "查询 {provider} {done}/{total}",
  "stage.retrying": "重试 {attempt}/{max}　{current}",
  "stage.rechecking": "复筛待确认项 {done}/{total}",
  "stage.finished": "完成，共 {count} 个",

  "bstage.precheck": "预检查：{message}",
  "bstage.resolveLoader": "识别加载器完成",
  "bstage.download": "下载安装器 {percent}%",
  "bstage.install": "安装服务端：{message}",
  "bstage.copyMods": "复制模组 {done}/{total}",
  "bstage.copyConfigs": "复制配置 {done}/{total}　{current}",
  "bstage.writeScripts": "生成启动脚本",
  "bstage.firstLaunch": "首次启动：{message}",
  "bstage.verifyLaunch": "验证启动：{message}",
  "bstage.packaging": "打包：{message}",
  "bstage.done": "完成",
  "bstage.failed": "{stage}失败：{error}",

  /* ═══════════════ 语义标签 ═══════════════ */

  "side.both": "两端都需要",
  "side.bothAdvice": "需复制到服务端，缺失会导致联机异常",
  "side.client": "仅客户端",
  "side.clientAdvice": "服务端无需装配，可移出",
  "side.unresolved": "待确认",
  "side.unresolvedAdvice": "尚未查清，建议人工确认后再处理",

  "conf.certain": "确定",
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
