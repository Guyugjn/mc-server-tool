function Convert-JvmArgfile($java, $source, $destination) {
  $probe = New-Object System.Diagnostics.Process
  $probe.StartInfo.FileName = $java
  $probe.StartInfo.Arguments = '-Xms16M -Xmx32M -XshowSettings:properties -version'
  $probe.StartInfo.UseShellExecute = $false
  $probe.StartInfo.CreateNoWindow = $true
  $probe.StartInfo.RedirectStandardOutput = $true
  $probe.StartInfo.RedirectStandardError = $true
  try {
    if (-not $probe.Start()) { throw '无法启动所选 Java 的编码探测。' }
    $stdout = $probe.StandardOutput.ReadToEndAsync()
    $stderr = $probe.StandardError.ReadToEndAsync()
    if (-not $probe.WaitForExit(10000)) {
      $probe.Kill()
      $probe.WaitForExit()
      throw '所选 Java 的编码探测超时。'
    }
    $settings = $stdout.GetAwaiter().GetResult() + "`n" + $stderr.GetAwaiter().GetResult()
    if ($probe.ExitCode -ne 0) { throw '所选 Java 的编码探测失败。' }
    $match = [regex]::Match($settings, '(?m)^\s*native\.encoding\s*=\s*([^\r\n]+)')
    if (-not $match.Success) { $match = [regex]::Match($settings, '(?m)^\s*sun\.jnu\.encoding\s*=\s*([^\r\n]+)') }
    if (-not $match.Success) { throw '所选 Java 未报告参数文件使用的系统编码。' }
    $encoding = [Text.Encoding]::GetEncoding($match.Groups[1].Value.Trim(), (New-Object Text.EncoderExceptionFallback), (New-Object Text.DecoderExceptionFallback))
    $utf8 = New-Object Text.UTF8Encoding($false, $true)
    $text = $utf8.GetString([IO.File]::ReadAllBytes($source)).TrimStart([char]0xFEFF)
    if ($text.IndexOf([char]0) -ge 0) { throw 'JVM 参数文件包含无法传递的 NUL 字符。' }
    $bytes = $encoding.GetBytes($text)
    $stream = [IO.File]::Open($destination, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    try { $stream.Write($bytes, 0, $bytes.Length) } finally { $stream.Dispose() }
  } catch {
    throw ('准备 Java 参数文件失败（请确认 UTF-8 内容及所选 Java 系统编码可表示全部字符）：' + $_.Exception.Message)
  } finally {
    $probe.Dispose()
  }
}
