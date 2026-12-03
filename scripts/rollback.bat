@echo off
rem SPDX-License-Identifier: GPL-2.0-only
rem 为 onyx 提供 OUC 模块、KPM 和分区镜像的分级回滚。默认仅校验备份并显示计划。
setlocal EnableExtensions DisableDelayedExpansion
set "ERRORLEVEL="
set "OUC_ROLLBACK_FILE=%~f0"
set "OUC_ROLLBACK_ARGC=0"

:collect
rem 用 CALL 读取字面参数，再核对原值与去引号值。
set "OUC_ROLLBACK_RAW_%OUC_ROLLBACK_ARGC%=?"
set "OUC_ROLLBACK_ARG_%OUC_ROLLBACK_ARGC%=|"
call set OUC_ROLLBACK_RAW_%OUC_ROLLBACK_ARGC%=%%1
call set "OUC_ROLLBACK_ARG_%OUC_ROLLBACK_ARGC%=%%~1"
if defined OUC_ROLLBACK_RAW_%OUC_ROLLBACK_ARGC% goto next
if defined OUC_ROLLBACK_ARG_%OUC_ROLLBACK_ARGC% goto next
goto run

:next
set /a OUC_ROLLBACK_ARGC+=1 >nul
shift /1
goto collect

:run
rem 使用系统自带的 Windows PowerShell 读取本文件中的 UTF-8 代码。
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -Command "$text = [IO.File]::ReadAllText($env:OUC_ROLLBACK_FILE, [Text.Encoding]::UTF8); $body = $text -csplit '(?m)^:powershell\r?$', 2; & ([scriptblock]::Create($body[1]))"
exit /b %errorlevel%

:powershell
$ErrorActionPreference = 'Stop'

function Show-Usage {
    throw @'
用法：
  rollback L0 [--execute]
  rollback L1 [--execute]
  rollback L2
  rollback L3 <备份目录> <a|b> [分区...] [--execute]
  rollback L4
L3 省略分区时选中指定槽的六个物理分区。vendor_dlkm 须单独指定。
'@
}

function Confirm-Plan {
    [Console]::Write('请输入「确认」或「CONFIRM」继续：')
    $answer = [Console]::ReadLine()
    [Console]::WriteLine()
    if (![string]::Equals($answer, '确认', [StringComparison]::Ordinal) -and
        ![string]::Equals($answer, 'CONFIRM', [StringComparison]::Ordinal)) {
        throw '未确认，已中止。'
    }
}

function Find-Tool([string]$Name) {
    $tool = Get-Command -Name $Name -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if (!$tool) { throw "找不到 $Name，请检查 PATH。" }
    $tool.Path
}

function Invoke-Tool {
    param([string]$Tool, [string[]]$Arguments, [string]$Failure, [switch]$IncludeStderr)

    # fastboot 的 getvar 成功时也会写入标准错误流。
    $ErrorActionPreference = 'Continue'
    $global:LASTEXITCODE = $null
    if ($IncludeStderr) {
        $output = & $Tool @Arguments 2>&1
    } else {
        $output = & $Tool @Arguments 2>$null
    }
    if ($null -eq $LASTEXITCODE -or $LASTEXITCODE -ne 0) { throw $Failure }
    $output | ForEach-Object { [string]$_ }
}

function Get-FastbootVariable([string]$Tool, [string]$Serial, [string]$Name) {
    $output = Invoke-Tool $Tool @('-s', $Serial, 'getvar', $Name) "无法读取 fastboot 变量 $Name。" -IncludeStderr
    $field = '^[ \t]*(?:\(bootloader\)[ \t]+)?' + $Name + ':[ \t]*([^\s]+)[ \t]*$'
    $values = @(foreach ($line in $output) {
        if ($line -cmatch $field) { $Matches[1] }
    })
    if ($values.Count -ne 1) { throw "无法识别 fastboot 变量 $Name。" }
    $values[0]
}

function Get-VerifiedSerial([string]$Tool, [string]$Name) {
    $listing = @(Invoke-Tool $Tool @('devices') "无法执行 $Name devices。" | Where-Object {
        $_ -cnotmatch '^[ \t]*$' -and !($Name -ceq 'adb' -and $_ -ceq 'List of devices attached')
    })
    if ($listing.Count -ne 1) { throw "$Name 必须恰好检测到一台设备（当前 $($listing.Count) 台）。" }
    if ($listing[0] -cnotmatch '^[ \t]*([0-9A-Za-z._:%\[\]-]+)[ \t]+([^\s]+)[ \t]*$' -or
        $Matches[1].StartsWith('-')) {
        throw "$Name 返回的设备记录无效。"
    }
    $serial = $Matches[1]
    $state = $Matches[2]

    if ($Name -ceq 'adb') {
        if ($state -cne 'device') { throw 'ADB 设备需要联机并完成 USB 调试授权。' }
        $product = @(Invoke-Tool $Tool @('-s', $serial, 'shell', 'getprop', 'ro.product.device') '无法读取 ADB 设备代号。')
    } else {
        if ($state -cne 'fastboot') { throw '设备需要处于 fastboot 模式。' }
        $product = @(Get-FastbootVariable $Tool $serial 'product')
    }
    if ($product.Count -ne 1 -or ![string]::Equals($product[0], 'onyx', [StringComparison]::Ordinal)) {
        throw '设备代号校验失败，要求 onyx。'
    }
    $serial
}

function Invoke-AdbRoot([string]$Tool, [string]$Serial, [string]$Command, [string]$Failure) {
    # 保留传给 Android shell 的单引号，使命令作为一个参数传给 su -c。
    Invoke-Tool $Tool @('-s', $Serial, 'shell', "su -c '$Command'") $Failure
}

function Invoke-ModuleRollback([string]$Level, [bool]$Execute) {
    if ($Level -ceq 'L0') {
        $commands = @(
            'if test -d /data/adb/modules/ouc; then echo present; else echo absent; fi'
            'ksud module disable ouc'
            'ksud module uninstall ouc'
        )
    } else {
        $commands = @('ksud kpm list', 'ksud kpm unload ouc')
    }
    "$Level 回滚计划（仅当找到 ouc 时执行禁用或卸载）："
    '  adb devices'
    '  adb -s "<设备序列号>" shell getprop ro.product.device'
    foreach ($command in $commands) {
        '  adb -s "<设备序列号>" shell "su -c ''{0}''"' -f $command
    }
    if (!$Execute) { return }

    Confirm-Plan
    $tool = Find-Tool 'adb'
    $serial = Get-VerifiedSerial $tool 'adb'
    $output = @(Invoke-AdbRoot $tool $serial $commands[0] '无法检查 ouc 的状态。')
    if ($Level -ceq 'L0') {
        if ($output.Count -eq 1 -and $output[0] -ceq 'absent') {
            'OUC 模块未安装，无需操作。'
            return
        }
        if ($output.Count -ne 1 -or $output[0] -cne 'present') {
            throw '无法识别 OUC 模块的检查结果。'
        }
        $null = Invoke-AdbRoot $tool $serial $commands[1] '禁用 OUC 模块失败。'
        $null = Invoke-AdbRoot $tool $serial $commands[2] 'OUC 模块已禁用，标记卸载失败。'
        'OUC 模块已禁用，已标记为下次开机时卸载。'
    } else {
        if (!($output -cmatch '^[ \t]*ouc[ \t]*$')) {
            'KPM ouc 未加载，无需操作。'
            return
        }
        $null = Invoke-AdbRoot $tool $serial $commands[1] '卸载 KPM ouc 失败。'
        'KPM ouc 已卸载。'
    }
}

function Read-BackupLines([string]$File) {
    try { [IO.File]::ReadAllLines($File, [Text.Encoding]::UTF8) }
    catch { throw "无法读取备份清单：$File" }
}

function Get-ImageRecord([string]$Dir, [string]$Target, [string]$Certutil) {
    $imageName = "$Target.img"
    $image = Join-Path $Dir $imageName
    $file = Get-Item -LiteralPath $image -Force -ErrorAction SilentlyContinue
    if ($file -isnot [IO.FileInfo]) { throw "镜像文件不存在或不可读：$image" }

    # 清单中的路径只用于匹配文件名，实际读取固定位置的镜像。
    $hashes = @(foreach ($line in (Read-BackupLines (Join-Path $Dir 'SHA256SUMS'))) {
        if ($line -cmatch '^\\?([0-9a-fA-F]{64}) [ *](.+)$') {
            $name = ($Matches[2] -split '[/\\]')[-1]
            if ([string]::Equals($name, $imageName, [StringComparison]::Ordinal)) {
                $Matches[1].ToLowerInvariant()
            }
        }
    })
    if ($hashes.Count -gt 1) { throw "SHA256SUMS 中有重复记录：$imageName" }
    if ($hashes.Count -eq 0) { throw "SHA256SUMS 中缺少有效记录：$imageName" }

    $output = Invoke-Tool $Certutil @('-hashfile', $image, 'SHA256') "无法计算 SHA256：$image"
    $actual = @((@($output) -replace '[ \t]', '') -cmatch '^[0-9a-fA-F]{64}$')
    if ($actual.Count -ne 1 -or $actual[0] -ine $hashes[0]) { throw "SHA256 校验失败：$image" }

    $sizes = @(foreach ($line in (Read-BackupLines (Join-Path $Dir 'partitions.txt'))) {
        $columns = $line.Trim(" $([char]9)") -split '[ \t]+'
        if ([string]::Equals($columns[0], $Target, [StringComparison]::Ordinal)) {
            if ($columns.Count -ne 3 -or $columns[2] -cnotmatch '^[0-9]+$') {
                throw "分区大小记录无效：$Target"
            }
            $size = $columns[2].TrimStart('0')
            if ($size.Length -eq 0) { '0' } else { $size }
        }
    })
    if ($sizes.Count -gt 1) { throw "partitions.txt 中有重复记录：$Target" }
    if ($sizes.Count -eq 0) { throw "partitions.txt 中缺少大小记录：$Target" }
    try {
        $file.Refresh()
        $length = $file.Length.ToString([Globalization.CultureInfo]::InvariantCulture)
    } catch {
        throw "无法读取镜像大小：$image"
    }
    if ($length -cne $sizes[0]) {
        throw "镜像字节数与 partitions.txt 不符：$image"
    }
    [pscustomobject]@{ Target = $Target; Path = $image; Hash = $hashes[0]; Size = $sizes[0] }
}

function Invoke-ImageRollback([string]$BackupDir, [string]$Slot, [string[]]$Partitions, [bool]$Execute) {
    if ($Slot -cnotmatch '\A[ab]\z') { throw '槽位必须为 a 或 b。' }
    $physical = @('boot', 'init_boot', 'vendor_boot', 'dtbo', 'vbmeta', 'vbmeta_system')
    $allowed = $physical + 'vendor_dlkm'
    if (!$Partitions.Count) { $Partitions = $physical }
    $selected = @()
    foreach ($partition in $Partitions) {
        if ([Array]::IndexOf($allowed, $partition) -eq -1) { throw "分区不在白名单：$partition" }
        if ([Array]::IndexOf($selected, $partition) -eq -1) { $selected += $partition }
    }
    $logical = $selected -ccontains 'vendor_dlkm'
    if ($logical -and $selected.Count -gt 1) {
        throw '物理分区与逻辑分区须分两次刷写，请单独运行 vendor_dlkm。'
    }

    if (!$BackupDir) { throw '请指定备份目录。' }
    $dir = Get-Item -LiteralPath $BackupDir -Force -ErrorAction SilentlyContinue
    if ($dir -isnot [IO.DirectoryInfo]) { throw "备份目录不存在：$BackupDir" }
    $certutil = Find-Tool 'certutil.exe'
    $records = @(foreach ($partition in $selected) {
        Get-ImageRecord $dir.FullName "${partition}_$Slot" $certutil
    })

    'L3 回滚计划（执行前复核整批镜像）：'
    '  fastboot devices'
    '  fastboot -s "<设备序列号>" getvar product'
    if ($logical) { '  fastboot -s "<设备序列号>" getvar is-userspace' }
    foreach ($record in $records) {
        $partition = $record.Target.Substring(0, $record.Target.Length - 2)
        "  分区：$partition；槽位：$Slot"
        "  镜像：$($record.Path)"
        "  SHA256：$($record.Hash)"
        "  字节数：$($record.Size)"
        "  回滚：再次运行本脚本刷入同一备份（槽位 $Slot，分区 $partition）。"
        '  fastboot -s "<设备序列号>" flash {0} "{1}"' -f $record.Target, $record.Path
    }
    if (!$Execute) { return }

    Confirm-Plan
    $tool = Find-Tool 'fastboot'
    $serial = Get-VerifiedSerial $tool 'fastboot'
    foreach ($record in $records) {
        $current = Get-ImageRecord $dir.FullName $record.Target $certutil
        if ($current.Hash -cne $record.Hash -or $current.Size -cne $record.Size) {
            throw "确认后备份清单已变更：$($record.Target).img"
        }
    }
    if ($logical) {
        try { $mode = Get-FastbootVariable $tool $serial 'is-userspace' }
        catch { $mode = '' }
        if (![string]::Equals($mode, 'yes', [StringComparison]::Ordinal)) {
            throw 'vendor_dlkm 需要 fastbootd，请先手动运行 fastboot reboot fastboot，再重新运行本脚本。'
        }
    }
    foreach ($record in $records) {
        $null = Invoke-Tool $tool @('-s', $serial, 'flash', $record.Target, $record.Path) "刷写 $($record.Target) 失败，已停止。"
        "已刷入 $($record.Target)。"
    }
    '如需重启请手动运行 fastboot reboot'
}

function Main {
    $count = [int]$env:OUC_ROLLBACK_ARGC
    $cli = @(for ($i = 0; $i -lt $count; $i++) {
        $raw = [string][Environment]::GetEnvironmentVariable("OUC_ROLLBACK_RAW_$i")
        $arg = [string][Environment]::GetEnvironmentVariable("OUC_ROLLBACK_ARG_$i")
        $quoted = '"' + $arg + '"'
        if ($arg.Contains('"') -or
            (![string]::Equals($raw, $arg, [StringComparison]::Ordinal) -and
             ![string]::Equals($raw, $quoted, [StringComparison]::Ordinal))) {
            throw '命令行参数格式无效。含空格或特殊字符的路径请用双引号括起。'
        }
        $arg
    })
    if (!$count -or $cli[0] -cnotmatch '\AL[0-4]\z') { Show-Usage }
    $level = $cli[0]
    $execute = [string]::Equals($cli[$count - 1], '--execute', [StringComparison]::Ordinal)
    if ($execute) { $count-- }

    switch -CaseSensitive ($level) {
        { $_ -in 'L0', 'L1' } {
            if ($count -ne 1) { Show-Usage }
            Invoke-ModuleRollback $level $execute
        }
        'L2' {
            if ($execute -or $count -ne 1) { Show-Usage }
            'L2 KernelSU 安全模式'
            '1. 开机出现第一屏后，连续快速按下并松开音量下键 3 次以上，请勿长按。'
            '2. 进入安全模式后，KernelSU 会禁用所有模块。模块写入 initrc 的代码仍会执行。'
            '3. 可以获得 root shell 时，用 ksud module disable ouc 或 ksud module uninstall ouc 手动救援。'
            '官方说明：https://kernelsu.org/zh_CN/guide/rescue-from-bootloop.html'
        }
        'L3' {
            if ($count -lt 3) { Show-Usage }
            $partitions = @()
            if ($count -gt 3) { $partitions = $cli[3..($count - 1)] }
            Invoke-ImageRollback $cli[1] $cli[2] $partitions $execute
        }
        'L4' {
            if ($execute -or $count -ne 1) { Show-Usage }
            'L4 重刷完整系统包'
            '当前系统为 crDroid 13.1（Android 17，onyx）。请从 crDroid 官方渠道下载同版本完整包，在 recovery 中刷入；版本号与下载地址待维护者提供/确认。'
            '小米官方线刷包会换回官方系统并清除 root，只作最后手段。先备份用户数据，核对机型与官方校验值后手动操作。'
        }
    }
}

$oldInput = [Console]::InputEncoding
$oldOutput = [Console]::OutputEncoding
try {
    $utf8 = [Text.UTF8Encoding]::new($false)
    [Console]::InputEncoding = $utf8
    [Console]::OutputEncoding = $utf8
    Main
    exit 0
} catch {
    [Console]::Error.WriteLine("错误：$($_.Exception.Message)")
    exit 1
} finally {
    [Console]::InputEncoding = $oldInput
    [Console]::OutputEncoding = $oldOutput
}
