[CmdletBinding()]
param(
    [string]$EvidenceRoot = (Join-Path ([IO.Path]::GetTempPath()) 'mcservertool-smoke-evidence'),
    [ValidateRange(5, 180)][int]$TimeoutSeconds = 60,
    [switch]$ScanProgress,
    [switch]$ReuseIsolatedBuild,
    [string]$BuiltExecutable,
    [switch]$CacheMigration,
    [string]$LegacyCacheFixture,
    [switch]$VisualEvidence,
    [switch]$FirstRun,
    [ValidateSet('paper', 'graphite')][string]$Skin = 'paper',
    [switch]$ReportBuiltExecutable
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if ([Environment]::OSVersion.Platform -ne 'Win32NT') { throw '桌面冒烟仅支持 Windows。' }
if ($PSVersionTable.PSEdition -ne 'Desktop') { throw '请用 Windows PowerShell 5.1 运行桌面冒烟。' }
if ($FirstRun -and $ScanProgress) { throw '首次引导与记住目录的扫描场景须分开验证。' }
$repo = Split-Path -Parent $PSScriptRoot
$runId = [Guid]::NewGuid().ToString('N')
$evidence = New-Item -Path (Join-Path $EvidenceRoot $runId) -ItemType Directory
$trace = Join-Path $evidence.FullName 'smoke.log'
$runPath = Join-Path ([IO.Path]::GetTempPath()) "mcservertool-smoke-$runId"
$data = Join-Path $runPath 'data'
$phase = '准备'
$window = [IntPtr]::Zero
$owner = $null
$process = $null
$failure = $null

function Write-SmokeLog([string]$Message) {
    $line = '{0:o} [{1}] {2}' -f [DateTime]::UtcNow, $phase, $Message
    Add-Content -LiteralPath $trace -Value $line -Encoding UTF8
    Write-Host $line
}

function Convert-SmokePath([string]$Value) {
    if ($Value.StartsWith('\\?\UNC\')) { $Value = '\\' + $Value.Substring(8) }
    elseif ($Value.StartsWith('\\?\')) { $Value = $Value.Substring(4) }
    [IO.Path]::GetFullPath($Value)
}

function Get-StartupEvent([string]$Message) {
    $log = Join-Path $data 'logs\modtriage.jsonl'
    if (!(Test-Path -LiteralPath $log -PathType Leaf)) { return }
    foreach ($line in Get-Content -LiteralPath $log -Encoding UTF8) {
        try { $entry = ConvertFrom-Json -InputObject $line -ErrorAction Stop }
        catch { continue } # 写入中的最后一行交给下一轮。
        if ($entry.PSObject.Properties['message'] -and $entry.message -ceq $Message) { return $entry }
    }
}

function Get-OwnedWindow([switch]$AllowOtherTitle) {
    $process.Refresh()
    $handle = $process.MainWindowHandle
    if ($handle -ne [IntPtr]::Zero -and [SmokeDesktop]::IsWindowVisible($handle) -and
        [SmokeDesktop]::WindowPid($handle) -eq $process.Id -and
        ($AllowOtherTitle -or $process.MainWindowTitle -ceq $title)) { $handle }
}

function Get-UiElement([string]$Name, $ControlType = $null, [switch]$AllowOffscreen, [switch]$Regex) {
    if ([SmokeDesktop]::WindowPid($window) -ne $process.Id) { throw '原主窗口句柄已失效。' }
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $conditions = @()
    if (!$Regex) {
        $conditions += [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::NameProperty, $Name)
    }
    if ($null -ne $ControlType) {
        $conditions += [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty, $ControlType)
    }
    if (!$AllowOffscreen) {
        $conditions += [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::IsOffscreenProperty, $false)
    }
    if ($conditions.Count -eq 0) {
        $condition = [System.Windows.Automation.Condition]::TrueCondition
    } elseif ($conditions.Count -eq 1) {
        $condition = $conditions[0]
    } else {
        $condition = [System.Windows.Automation.AndCondition]::new([System.Windows.Automation.Condition[]]$conditions)
    }
    if (!$Regex) { return $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition) }
    foreach ($element in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $condition)) {
        if ($element.Current.Name -cmatch $Name) { return $element }
    }
}

function Wait-Smoke([string]$Description, [scriptblock]$Probe) {
    while ($clock.Elapsed.TotalSeconds -lt $TimeoutSeconds) {
        if ($process.HasExited) { throw "程序在等待${Description}时退出（退出码 $($process.ExitCode)）。" }
        try { $value = & $Probe } catch [System.Windows.Automation.ElementNotAvailableException] { $value = $null }
        if ($value) { return $value }
        Start-Sleep -Milliseconds 250
    }
    throw "${Description}未在启动后的 $TimeoutSeconds 秒内出现。"
}

function Invoke-OwnedButton([string]$Name, [switch]$Regex) {
    $button = Wait-Smoke $Name { Get-UiElement $Name ([System.Windows.Automation.ControlType]::Button) -Regex:$Regex }
    $pattern = $null
    if ($button.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) {
        $pattern.Invoke()
        return
    }
    if ($button.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$pattern)) {
        $pattern.Toggle()
        return
    }
    if ($button.TryGetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern, [ref]$pattern)) {
        if ($pattern.Current.ExpandCollapseState -eq [System.Windows.Automation.ExpandCollapseState]::Collapsed) { $pattern.Expand() }
        else { $pattern.Collapse() }
        return
    }
    throw "「$Name」没有 Windows UI Automation 操作入口。"
}

function Move-OwnedContentDown {
    if ([SmokeDesktop]::WindowPid($window) -ne $process.Id) { throw '原主窗口句柄已失效。' }
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $scroll = [System.Windows.Automation.ScrollPattern]::Pattern
    $condition = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::IsScrollPatternAvailableProperty, $true)
    foreach ($element in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $condition)) {
        $pattern = $null
        if ($element.TryGetCurrentPattern($scroll, [ref]$pattern) -and $pattern.Current.VerticallyScrollable -and
            $pattern.Current.VerticalScrollPercent -lt 100) {
            $pattern.Scroll([System.Windows.Automation.ScrollAmount]::NoAmount, [System.Windows.Automation.ScrollAmount]::SmallIncrement)
            return
        }
    }
    # Chromium 可能不向 UIA 公开网页滚动模式。只对确认在前台的自有窗口滚动。
    [SmokeDesktop]::ScrollOwnedWindow($window)
}

function Save-SmokeScreenshot([string]$FileName = 'failure.png') {
    $handle = Get-OwnedWindow -AllowOtherTitle
    if (!$handle) { throw '程序未留下可截图的自有窗口。' }
    $path = Join-Path $evidence.FullName $FileName
    [SmokeDesktop]::SaveWindow($handle, $path)
    Write-SmokeLog "已保存自有窗口截图：$FileName"
}

# 删除本次运行创建的隔离临时目录，返回是否真的删掉。
#
# WebView2 的浏览器子进程可能比主进程晚一步释放 user-data 目录里的日志句柄，
# 主进程刚退出时立刻删除会撞上「文件正被另一个进程使用」。这里做有限次重试；
# 路径校验不通过仍然直接抛错，那是真的异常。
function Remove-SmokeRunDirectory {
    $resolved = (Resolve-Path -LiteralPath $runPath).ProviderPath
    if ($resolved -ine $runPath -or ((Get-Item -LiteralPath $resolved).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw '隔离临时路径校验不通过，未删除。'
    }
    for ($attempt = 1; $attempt -le 20; $attempt++) {
        try {
            Remove-Item -LiteralPath $resolved -Recurse -Force -ErrorAction Stop
            return $true
        } catch {
            if ($attempt -eq 20) { return $false }
            Start-Sleep -Milliseconds 500
        }
    }
    return $false
}

try {
    Write-SmokeLog "证据目录：$($evidence.FullName)"
    $run = New-Item -Path $runPath -ItemType Directory
    Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, WindowsBase, System.Drawing, System.Windows.Forms
    Add-Type -ReferencedAssemblies System.Drawing, System.Windows.Forms -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows.Forms;

public sealed class SmokeDesktop : IDisposable {
    [StructLayout(LayoutKind.Sequential)] struct BasicLimits {
        public long ProcessTime, JobTime;
        public uint Flags;
        public UIntPtr MinWorkingSet, MaxWorkingSet;
        public uint ActiveProcesses;
        public UIntPtr Affinity;
        public uint Priority, Scheduling;
    }
    [StructLayout(LayoutKind.Sequential)] struct ExtendedLimits {
        public BasicLimits Basic;
        public ulong ReadOperations, WriteOperations, OtherOperations, ReadBytes, WriteBytes, OtherBytes;
        public UIntPtr ProcessMemory, JobMemory, PeakProcessMemory, PeakJobMemory;
    }
    [StructLayout(LayoutKind.Sequential)] struct StartupInfo {
        public int Size;
        public IntPtr Reserved, Desktop, Title;
        public uint X, Y, Width, Height, XChars, YChars, Fill, Flags;
        public ushort Show, ReservedSize;
        public IntPtr ReservedData, Input, Output, Error;
    }
    [StructLayout(LayoutKind.Sequential)] struct NativeProcess {
        public IntPtr Process, Thread;
        public int ProcessId, ThreadId;
    }
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int Left, Top, Right, Bottom; }

    [DllImport("kernel32.dll", SetLastError = true, ExactSpelling = true)] static extern IntPtr CreateJobObjectW(IntPtr attributes, IntPtr name);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool SetInformationJobObject(IntPtr job, int kind, ref ExtendedLimits limits, int length);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true, ExactSpelling = true)] static extern bool CreateProcessW(string image, StringBuilder command, IntPtr pa, IntPtr ta, bool inherit, uint flags, IntPtr environment, string cwd, ref StartupInfo start, out NativeProcess process);
    [DllImport("kernel32.dll", SetLastError = true)] static extern uint ResumeThread(IntPtr thread);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool TerminateProcess(IntPtr process, uint exitCode);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool CloseHandle(IntPtr handle);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out int pid);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr window, uint flags);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(Point point);
    [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] static extern bool GetCursorPos(out Point point);
    [DllImport("user32.dll")] static extern void mouse_event(uint flags, uint dx, uint dy, int data, UIntPtr info);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);

    IntPtr job;
    static void Require(bool ok, string operation) {
        if (!ok) throw new Win32Exception(Marshal.GetLastWin32Error(), operation);
    }
    public Process Start(string image, string cwd) {
        job = CreateJobObjectW(IntPtr.Zero, IntPtr.Zero);
        Require(job != IntPtr.Zero, "无法创建冒烟进程作业对象");
        var limits = new ExtendedLimits();
        limits.Basic.Flags = 0x2000; // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        const int extendedLimitInformation = 9;
        Require(SetInformationJobObject(job, extendedLimitInformation, ref limits, Marshal.SizeOf(limits)), "无法启用作业结束时清理");
        var start = new StartupInfo { Size = Marshal.SizeOf(typeof(StartupInfo)) };
        NativeProcess native;
        // 先挂起，继承冒烟环境，加入作业后才运行；后代也属于该作业。
        const uint createSuspended = 4;
        Require(CreateProcessW(image, new StringBuilder("\"" + image + "\""), IntPtr.Zero, IntPtr.Zero, false, createSuspended, IntPtr.Zero, cwd, ref start, out native), "无法启动隔离副本");
        try {
            Require(AssignProcessToJobObject(job, native.Process), "无法将隔离副本加入作业；未运行应用");
            Process managed = Process.GetProcessById(native.ProcessId);
            try {
                var keepHandle = managed.Handle;
                Require(ResumeThread(native.Thread) != uint.MaxValue, "无法恢复隔离副本的主线程");
                return managed;
            } catch { managed.Dispose(); throw; }
        } catch { TerminateProcess(native.Process, 1); throw; }
        finally { CloseHandle(native.Thread); CloseHandle(native.Process); }
    }
    public void Dispose() {
        if (job == IntPtr.Zero) return;
        var handle = job;
        job = IntPtr.Zero;
        Require(CloseHandle(handle), "无法关闭隔离进程作业对象");
    }
    public static int WindowPid(IntPtr window) {
        int id;
        GetWindowThreadProcessId(window, out id);
        return id;
    }
    public static void ScrollOwnedWindow(IntPtr window) {
        if (GetForegroundWindow() != window) return;
        var previousDpi = SetThreadDpiAwarenessContext(new IntPtr(-4));
        try {
            Rect rect;
            Point cursor;
            if (!GetWindowRect(window, out rect) || !GetCursorPos(out cursor)) return;
            var point = new Point(rect.Left + (rect.Right - rect.Left) * 3 / 4,
                rect.Top + (rect.Bottom - rect.Top) * 2 / 3);
            if (GetAncestor(WindowFromPoint(point), 2) != window) return;
            if (!SetCursorPos(point.X, point.Y)) return;
            try {
                if (GetForegroundWindow() == window && GetAncestor(WindowFromPoint(point), 2) == window)
                    mouse_event(0x0800, 0, 0, -120, UIntPtr.Zero);
            } finally { SetCursorPos(cursor.X, cursor.Y); }
        } finally { if (previousDpi != IntPtr.Zero) SetThreadDpiAwarenessContext(previousDpi); }
    }
    public static void SaveWindow(IntPtr window, string path) {
        // 仅截取当前前台的自有窗口，不捕获整张桌面或其他窗口。
        if (GetForegroundWindow() != window) throw new InvalidOperationException("自有窗口不在前台，未采集其他窗口的画面");
        var previous = SetThreadDpiAwarenessContext(new IntPtr(-4));
        try {
            Rect rect;
            if (!GetWindowRect(window, out rect)) throw new InvalidOperationException("读取窗口位置失败");
            var bounds = Rectangle.Intersect(Rectangle.FromLTRB(rect.Left, rect.Top, rect.Right, rect.Bottom), SystemInformation.VirtualScreen);
            if (bounds.Width <= 0 || bounds.Height <= 0) throw new InvalidOperationException("自有窗口不在可见屏幕内");
            using (var bitmap = new Bitmap(bounds.Width, bounds.Height)) {
                using (var graphics = Graphics.FromImage(bitmap)) graphics.CopyFromScreen(bounds.Location, Point.Empty, bounds.Size);
                if (GetForegroundWindow() != window) throw new InvalidOperationException("截图期间前台窗口变化，未保存画面");
                bitmap.Save(path, ImageFormat.Png);
            }
        } finally { if (previous != IntPtr.Zero) SetThreadDpiAwarenessContext(previous); }
    }
}
'@

    $phase = '构建隔离发行形态'
    $tauriConfig = Get-Content -LiteralPath (Join-Path $repo 'src-tauri\tauri.conf.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    $title = $tauriConfig.productName
    $exe = $tauriConfig.mainBinaryName + '.exe'
    $sdkFolder = 'smoke-app-data'
    $buildConfig = Join-Path $run.FullName 'tauri.smoke.json'
    @{ app = @{ appDirectoriesOverride = $sdkFolder } } | ConvertTo-Json -Depth 4 |
        Set-Content -LiteralPath $buildConfig -Encoding ASCII
    $targetDir = Join-Path $repo 'target\smoke-windows'
    if (!$ReuseIsolatedBuild -and !$BuiltExecutable) {
        $oldTarget = $env:CARGO_TARGET_DIR
        Push-Location -LiteralPath $repo
        try {
            $env:CARGO_TARGET_DIR = $targetDir
            $oldPreference = $ErrorActionPreference
            try {
                $ErrorActionPreference = 'Continue' # Windows PowerShell 保留原生 stderr 和退出码。
                & npm.cmd run tauri -- build --ci --no-bundle --config $buildConfig -- --locked 2>&1 |
                    Tee-Object -FilePath (Join-Path $evidence.FullName 'build.log') | Out-Host
                $buildExit = $LASTEXITCODE
            } finally { $ErrorActionPreference = $oldPreference }
            if ($buildExit -ne 0) { throw "Tauri 发行形态构建失败（退出码 $buildExit）。" }
        } finally {
            $env:CARGO_TARGET_DIR = $oldTarget
            Pop-Location
        }
    }
    $built = if ($BuiltExecutable) { (Resolve-Path -LiteralPath $BuiltExecutable).Path } else { Join-Path $targetDir "release\$exe" }
    if ($ReportBuiltExecutable) {
        if (!$env:GITHUB_OUTPUT) { throw '缺少用于回传构建产物路径的 GITHUB_OUTPUT。' }
        # GitHub 输出要求无 BOM 的 UTF-8；Windows PowerShell 的 -Encoding UTF8 会添加 BOM。
        [IO.File]::AppendAllText($env:GITHUB_OUTPUT, "built_executable=$built`n", [Text.UTF8Encoding]::new($false))
    }
    $versionInfo = [Diagnostics.FileVersionInfo]::GetVersionInfo($built)
    if ($versionInfo.ProductVersion -cne $tauriConfig.version -or $versionInfo.FileVersion -cne $tauriConfig.version) {
        throw "发行 EXE 的 PE 版本应为 $($tauriConfig.version)，实际 ProductVersion=$($versionInfo.ProductVersion)，FileVersion=$($versionInfo.FileVersion)。"
    }
    $isolatedExe = Join-Path $run.FullName $exe
    Copy-Item -LiteralPath $built -Destination $isolatedExe
    $imageHash = (Get-FileHash -LiteralPath $isolatedExe -Algorithm SHA256).Hash
    if ($imageHash -ne (Get-FileHash -LiteralPath $built -Algorithm SHA256).Hash) { throw '隔离副本的完整性检查失败。' }
    Write-SmokeLog "已复制发行形态 EXE，SHA-256：$imageHash"

    $phase = '准备仅供冒烟的数据'
    New-Item -Path $data -ItemType Directory | Out-Null
    $config = Join-Path $data 'config.json'
    $sources = @('mcmod', 'minekuai', 'modrinth', 'curseforge', 'builtin-client-list')
    $fixture = @{
        sources = @(for ($index = 0; $index -lt $sources.Count; $index++) {
            @{ id = $sources[$index]; enabled = $false; order = $index + 1 }
        })
        recheck = @{ enabled = $false }
        ui = @{ first_run_done = !$FirstRun; skin = $Skin; theme = $(if ($Skin -eq 'graphite') { 'dark' } else { 'light' }) }
    }
    if ($CacheMigration) {
        $cacheRoot = Join-Path $data 'cache'
        New-Item -Path $cacheRoot -ItemType Directory | Out-Null
        $preserved = Join-Path $cacheRoot '用户文件.json'
        [IO.File]::WriteAllText($preserved, '不可改动')
        $legacyPattern = '^v2-fnv1a64-[0-9a-f]{16}\.json$'
        if ($LegacyCacheFixture) {
            $oldCache = Get-Item -LiteralPath $LegacyCacheFixture
            if (!$oldCache.PSIsContainer -or ($oldCache.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                throw '缓存夹具必须是普通目录。'
            }
            $legacyFiles = @(Get-ChildItem -LiteralPath $oldCache.FullName -File -Force | Where-Object {
                $_.Name -cmatch $legacyPattern -and !($_.Attributes -band [IO.FileAttributes]::ReparsePoint)
            })
            if ($legacyFiles.Count -eq 0) { throw '缓存夹具中没有符合旧格式的文件。' }
            foreach ($item in $legacyFiles) {
                $copy = Join-Path $cacheRoot $item.Name
                Copy-Item -LiteralPath $item.FullName -Destination $copy
                (Get-Item -LiteralPath $copy).LastWriteTimeUtc = $item.LastWriteTimeUtc
            }
            $legacyCount = $legacyFiles.Count
        } else {
            $legacy = Join-Path $cacheRoot 'v2-fnv1a64-89abcdef01234567.json'
            [IO.File]::WriteAllText($legacy, '{"results":[]}')
            $legacyCount = 1
        }
    }
    if ($ScanProgress) {
        Add-Type -AssemblyName System.IO.Compression
        $mods = Join-Path $run.FullName 'mods'
        New-Item -Path $mods -ItemType Directory | Out-Null
        for ($index = 1; $index -le 24; $index++) {
            $id = 'smoke{0:d2}' -f $index
            $jar = [IO.File]::Open((Join-Path $mods "$id.jar"), [IO.FileMode]::CreateNew)
            try {
                $zip = [IO.Compression.ZipArchive]::new($jar, [IO.Compression.ZipArchiveMode]::Create, $true)
                try {
                    $entry = $zip.CreateEntry('fabric.mod.json')
                    $writer = [IO.StreamWriter]::new($entry.Open(), [Text.UTF8Encoding]::new($false))
                    try { $writer.Write((@{ schemaVersion = 1; id = $id; name = $id; version = '1.0.0'; environment = 'server' } | ConvertTo-Json -Compress)) }
                    finally { $writer.Dispose() }
                } finally { $zip.Dispose() }
            } finally { $jar.Dispose() }
        }
        $fixture.paths = @{ last_mods_dir = $mods }
    }
    [IO.File]::WriteAllText($config, ($fixture | ConvertTo-Json -Depth 4))
    $noticeMarker = Join-Path $data '.data-location-seen'
    if (!$FirstRun) { New-Item -Path $noticeMarker -ItemType File | Out-Null }
    $beforeHash = (Get-FileHash -LiteralPath $config -Algorithm SHA256).Hash
    $beforeWrite = (Get-Item -LiteralPath $config).LastWriteTimeUtc

    $phase = '启动真实桌面'
    $owner = New-Object SmokeDesktop
    $processEnv = @{
        WEBVIEW2_USER_DATA_FOLDER = (Join-Path $run.FullName $sdkFolder)
        WEBVIEW2_BROWSER_EXECUTABLE_FOLDER = $null
        WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = '--force-renderer-accessibility --disable-background-networking --disable-component-update --no-first-run --disable-sync --proxy-server=http://127.0.0.1:1'
        HTTP_PROXY = 'http://127.0.0.1:1'
        HTTPS_PROXY = 'http://127.0.0.1:1'
        ALL_PROXY = 'http://127.0.0.1:1'
        NO_PROXY = $null
        MODTRIAGE_LOG = 'info,modtriage=debug'
    }
    $oldEnv = @{}
    try {
        foreach ($name in $processEnv.Keys) {
            $oldEnv[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
            [Environment]::SetEnvironmentVariable($name, $processEnv[$name], 'Process')
        }
        $clock = [Diagnostics.Stopwatch]::StartNew()
        $process = $owner.Start($isolatedExe, $run.FullName)
    } finally {
        foreach ($name in $oldEnv.Keys) { [Environment]::SetEnvironmentVariable($name, $oldEnv[$name], 'Process') }
    }
    Write-SmokeLog "已启动隔离副本，PID：$($process.Id)"
    $window = Wait-Smoke '可见主窗口' { Get-OwnedWindow }
    Write-SmokeLog '找到进程自己的可见主窗口。'
    $loaded = Wait-Smoke '配置初始化打点' { Get-StartupEvent '配置初始化完成' }
    if (!$loaded.loaded -or $loaded.sources -cne '[]' -or (Convert-SmokePath $loaded.config) -ine (Convert-SmokePath $config)) {
        throw '冒烟配置未正常加载、配置路径未隔离或仍有启用的数据来源。'
    }
    $ready = Wait-Smoke '前端就绪打点' { Get-StartupEvent '前端已上报就绪' }
    if ((Convert-SmokePath $ready.data_dir) -ine (Convert-SmokePath $data)) { throw '应用上报的数据目录不是隔离目录。' }
    if (!(Test-Path -LiteralPath (Join-Path $run.FullName $sdkFolder) -PathType Container)) { throw '隔离的 Tauri/WebView2 目录未建立。' }

    if ($CacheMigration) {
        $phase = '验证自动合并旧缓存'
        $db = Join-Path $cacheRoot 'query-cache.redb'
        $null = Wait-Smoke '旧缓存已入库' {
            $left = @(Get-ChildItem -LiteralPath $cacheRoot -File -Force | Where-Object Name -CMatch $legacyPattern)
            if ((Test-Path -LiteralPath $db -PathType Leaf) -and $left.Count -eq 0) { $true }
        }
        if ([IO.File]::ReadAllText($preserved) -cne '不可改动') { throw '缓存迁移修改了未知文件。' }
        $dbBytes = (Get-Item -LiteralPath $db).Length
        Write-SmokeLog "程序启动后将 $legacyCount 个旧缓存文件合并到单库（$dbBytes 字节），保留未知文件。"
    }

    $buttonType = [System.Windows.Automation.ControlType]::Button
    if ($FirstRun) {
        $phase = '验证首次引导'
        $null = Wait-Smoke '首次数据位置说明' { Get-UiElement '知道了' $buttonType }
        if (Get-UiElement '选择 mods 目录' $buttonType) { throw '数据说明关闭前不应显示引导。' }
        if ($VisualEvidence) { Save-SmokeScreenshot 'first-run-data.png' }
        Invoke-OwnedButton '知道了'
        $null = Wait-Smoke '引导的目录操作' { Get-UiElement '选择 mods 目录' $buttonType }
        if ($VisualEvidence) { Save-SmokeScreenshot 'first-run-guide.png' }
        Invoke-OwnedButton '跳过引导'
        $null = Wait-Smoke '保存首次运行标记' {
            $state = [IO.File]::ReadAllText($config) | ConvertFrom-Json
            if ($state.ui.first_run_done -and (Test-Path -LiteralPath $noticeMarker -PathType Leaf)) { $true }
        }
        $beforeHash = (Get-FileHash -LiteralPath $config -Algorithm SHA256).Hash
        $beforeWrite = (Get-Item -LiteralPath $config).LastWriteTimeUtc
        Write-SmokeLog '数据说明和引导按顺序显示，跳过只记录已完成，不开始分类。'
    }

    $phase = '验证分类首屏'
    $null = Wait-Smoke '分类模组标题' { Get-UiElement '分类模组' ([System.Windows.Automation.ControlType]::Text) }
    $null = Wait-Smoke '分类三步轨道' {
        $pick = Get-UiElement '^选择目录 · ' $buttonType -Regex
        $scan = Get-UiElement '^扫描模组 · ' $buttonType -Regex
        $review = Get-UiElement '^分类结果 · ' $buttonType -Regex
        if ($pick -and $scan -and $review -and !$review.Current.IsEnabled) { $true }
    }
    if ($ScanProgress) {
        $phase = '验证分类日志按需展开'
        $null = Wait-Smoke '扫描步骤显示分类日志入口' { Get-UiElement '分类日志' $buttonType }
        if (Get-UiElement '^全部（0）$' $buttonType -Regex) { throw '分类日志筛选不应默认显示。' }
        if ($VisualEvidence) { Save-SmokeScreenshot 'classify-ready.png' }
        $phase = '验证分类进度及自动归档'
        $sourceHashes = @(Get-ChildItem -LiteralPath $mods -File -Filter '*.jar' | Get-FileHash -Algorithm SHA256 | Sort-Object Path)
        Invoke-OwnedButton '开始分类'
        $resultsSearch = '搜索模组'
        $null = Wait-Smoke '分类自动进入结果表' { Get-UiElement $resultsSearch ([System.Windows.Automation.ControlType]::Edit) }
        $null = Wait-Smoke '本次输出入口' { Get-UiElement '打开本次输出' $buttonType }
        $saved = Join-Path $data 'last-result.json'
        $result = Get-Content -LiteralPath $saved -Raw -Encoding UTF8 | ConvertFrom-Json
        if ($result.cancelled -or $result.summary.total -ne 24 -or $result.profiles.Count -ne 24) {
            throw '隔离扫描结果与合成档案数量不一致。'
        }
        $outputDirs = @(Get-ChildItem -LiteralPath $data -Directory | Where-Object { $_.Name -cmatch '^\d{4}年\d{2}月\d{2}日\d{2}时\d{2}分$' })
        if ($outputDirs.Count -ne 1) { throw "预期一个分钟命名的批次目录，实际 $($outputDirs.Count) 个。" }
        $copied = @(Get-ChildItem -LiteralPath $outputDirs[0].FullName -File -Filter '*.jar' -Recurse | Get-FileHash -Algorithm SHA256)
        if ($copied.Count -ne 24) { throw "便携分类目录中的合成档案数量应为 24，实际 $($copied.Count)。" }
        $sourceBeforeByName = @($sourceHashes | ForEach-Object { [PSCustomObject]@{ Name = Split-Path $_.Path -Leaf; SHA256 = $_.Hash } })
        $copiedByName = @($copied | ForEach-Object { [PSCustomObject]@{ Name = Split-Path $_.Path -Leaf; SHA256 = $_.Hash } })
        if (Compare-Object $sourceBeforeByName $copiedByName -Property Name,SHA256) { throw '自动归档文件名或 SHA-256 与合成源档案不一致。' }
        $sourceAfter = @(Get-ChildItem -LiteralPath $mods -File -Filter '*.jar' | Get-FileHash -Algorithm SHA256 | Sort-Object Path)
        if (Compare-Object $sourceHashes $sourceAfter -Property Path,Hash) { throw '复制改变了合成源档案。' }
        if (Get-UiElement '^整理输出 · ' $buttonType -Regex) { throw '分类模块仍显示手动整理步骤。' }
        Write-SmokeLog "自动保存 24 个合成档案到 data/$($outputDirs[0].Name)，副本摘要一致，源档案不变。"
        if ($VisualEvidence) { Save-SmokeScreenshot 'classify-results.png' }
        Invoke-OwnedButton '^扫描模组 · ' -Regex
        $progressBar = Wait-Smoke '返回扫描可查看真实进度' { Get-UiElement '扫描' ([System.Windows.Automation.ControlType]::ProgressBar) }
        $patternId = [System.Windows.Automation.RangeValuePattern]::Pattern
        $range = $null
        if (!$progressBar.TryGetCurrentPattern($patternId, [ref]$range) -or $range.Current.Value -ne 100) {
            throw '完成的扫描进度条未显示 100。'
        }
        Write-SmokeLog '已进入分类结果、显示本次输出入口，扫描进度为 100%。'
        Invoke-OwnedButton '分类日志'
        $null = Wait-Smoke '日志筛选记录数已更新' { Get-UiElement '^全部（[1-9]\d*）$' $buttonType -Regex }
        Invoke-OwnedButton '专注日志'
        try {
            [SmokeDesktop]::SaveWindow($window, (Join-Path $evidence.FullName 'scan-log.png'))
            Write-SmokeLog '已保存隔离窗口日志画面。'
        } catch { Write-SmokeLog "分类截图不可用：$($_.Exception.Message)" }
        # 分类允许记住路径和写结果，后续只读 IPC 以扫描完成后的配置为基线。
        $beforeHash = (Get-FileHash -LiteralPath $config -Algorithm SHA256).Hash
        $beforeWrite = (Get-Item -LiteralPath $config).LastWriteTimeUtc
    } else {
        $null = Wait-Smoke '首次分类的目录操作' { Get-UiElement '浏览目录' $buttonType }
        if ($VisualEvidence) { Save-SmokeScreenshot 'classify-empty.png' }
        Write-SmokeLog '分类标题、三步轨道和目录选择空状态已显示。'
    }

    if ($VisualEvidence) {
        $phase = '验证生成工作区'
        Invoke-OwnedButton '生成服务端'
        $null = Wait-Smoke '生成步骤已挂载' { Get-UiElement '^选择客户端实例 · ' $buttonType -Regex }
        Save-SmokeScreenshot 'build-workspace.png'
    }
    $phase = '实际操作只读 IPC'
    Invoke-OwnedButton '设置'
    Invoke-OwnedButton '扫描行为'
    if ($VisualEvidence) { Save-SmokeScreenshot 'settings.png' }
    $search = Wait-Smoke '设置搜索框' { Get-UiElement '搜索设置…' ([System.Windows.Automation.ControlType]::Edit) }
    $valuePattern = $null
    if (!$search.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$valuePattern)) {
        throw '设置搜索框没有 Windows UI Automation 输入入口。'
    }
    $valuePattern.SetValue('规则')
    Invoke-OwnedButton '判定规则'
    $count = Wait-Smoke '只读 IPC 返回的非零规则行数' { Get-UiElement '^共 [1-9]\d* 条规则$' -Regex -AllowOffscreen }
    $null = Wait-Smoke '可见规则表' {
        $heading = Get-UiElement '判定规则'
        $column = Get-UiElement '触发条件'
        if ($heading -and $column) { $column; return }
        Move-OwnedContentDown
    }
    Write-SmokeLog "只读 IPC 返回真实结果：$($count.Current.Name)；规则标题和触发条件列表头已显示。"
    if ((Get-FileHash -LiteralPath $config -Algorithm SHA256).Hash -ne $beforeHash -or
        (Get-Item -LiteralPath $config).LastWriteTimeUtc -ne $beforeWrite) { throw '只读冒烟期间夹具配置发生变更。' }
    if (!$ScanProgress -and (Test-Path -LiteralPath (Join-Path $data 'last-result.json'))) { throw '只读冒烟产生了扫描结果文件。' }

    $phase = '核对关于页发行版本'
    Invoke-OwnedButton '清除搜索'
    Invoke-OwnedButton '关于'
    $null = Wait-Smoke '关于页的程序版本' { Get-UiElement "v$($tauriConfig.version)" ([System.Windows.Automation.ControlType]::Text) }
    Write-SmokeLog "关于页与发行 EXE 的 PE 版本一致：v$($tauriConfig.version)。"
} catch {
    $failure = $_
    Write-SmokeLog "失败：$($_.Exception.Message)"
    if ($null -ne $process -and !$process.HasExited) {
        try { Save-SmokeScreenshot } catch { Write-SmokeLog "截图不可用：$($_.Exception.Message)" }
    } else {
        Write-SmokeLog '截图不可用：没有存活的冒烟窗口。'
    }
} finally {
    $phase = '收尾'
    try {
        if ($null -ne $owner) { $owner.Dispose() }
        if ($null -ne $process -and !$process.WaitForExit(5000)) { throw '自有程序未在作业关闭后退出。' }
        if ($null -ne $process) { Write-SmokeLog '已退出自有桌面程序并关闭进程作业对象。' }
    } catch {
        if ($null -eq $failure) { $failure = $_ }
        Write-SmokeLog "进程收尾失败：$($_.Exception.Message)"
    } finally {
        if ($null -ne $process) { $process.Dispose() }
    }
    try {
        if (Test-Path -LiteralPath (Join-Path $data 'logs') -PathType Container) {
            Copy-Item -LiteralPath (Join-Path $data 'logs') -Destination $evidence.FullName -Recurse
        }
        $fallback = Join-Path $data 'logs-unavailable.txt'
        if (Test-Path -LiteralPath $fallback -PathType Leaf) { Copy-Item -LiteralPath $fallback -Destination $evidence.FullName }
    } catch {
        if ($null -eq $failure) { $failure = $_ }
        Write-SmokeLog "日志归集失败：$($_.Exception.Message)"
    }
    # 失败时保留隔离现场；成功时删除本次运行创建的临时目录。
    # 删不掉（WebView2 句柄未释放）只记录，不把临时目录残留算成冒烟结论失败：
    # 日志与证据此时已经归集完，运行器也会清理自己的临时目录。
    if ($null -eq $failure) {
        try {
            if (!(Remove-SmokeRunDirectory)) {
                Write-SmokeLog "隔离临时目录未删除（WebView2 仍占用句柄，交由运行器清理）：$runPath"
            }
        } catch {
            $failure = $_
            Write-SmokeLog "临时目录收尾失败：$($_.Exception.Message)"
        }
    }
    if ($null -ne $failure) {
        Write-SmokeLog "隔离现场：$runPath"
        throw $failure
    }
    Write-SmokeLog 'Windows 桌面冒烟通过。'
}
