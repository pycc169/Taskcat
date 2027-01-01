# Taskcat · Windows 绿色便携版打包
# 前提：先执行 npx tauri build --no-bundle 生成 src-tauri/target/release/taskcat.exe
# exe 已把前端资源全部内嵌，解压即用，不联网；开启开机启动时会写入当前用户启动项。
$ErrorActionPreference = 'Stop'

$version = '1.0.5'
$root = Split-Path -Parent $PSScriptRoot
$exeSrc = @(
  (Join-Path $root 'src-tauri/target/release/taskcat.exe'),
  (Join-Path $root 'src-tauri/target/release/Taskcat.exe'),
  (Join-Path $root 'src-tauri/target/release/tixingmao.exe')
) | Where-Object { Test-Path $_ } | Select-Object -First 1
$releaseDir = Join-Path $root 'release'
$folderName = "Taskcat-$version-portable-win-x64"
$outDir = Join-Path $releaseDir $folderName
$zipPath = Join-Path $releaseDir "$folderName.zip"

if (-not $exeSrc) {
  throw "未找到编译产物：src-tauri/target/release/taskcat.exe`n请先运行：npx tauri build --no-bundle"
}

New-Item -ItemType Directory -Force -Path $outDir | Out-Null
Copy-Item $exeSrc (Join-Path $outDir 'Taskcat.exe') -Force
# MinGW 工具链构建的 exe 依赖同目录的 WebView2Loader.dll（MSVC 构建会静态链接）
$loaderCandidates = @(
  (Join-Path $root 'src-tauri/target/release/WebView2Loader.dll')
)
$loaderBuildDir = Join-Path $root 'src-tauri/target/release/build'
if (Test-Path $loaderBuildDir) {
  $loaderCandidates += Get-ChildItem $loaderBuildDir -Recurse -Filter 'WebView2Loader.dll' -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -match '\\x64\\' } |
    Select-Object -ExpandProperty FullName
}
$loader = $loaderCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if ($loader) {
  Copy-Item $loader (Join-Path $outDir 'WebView2Loader.dll') -Force
} else {
  Write-Warning '未找到 WebView2Loader.dll，生成的绿色版可能无法在其他电脑上启动'
}
foreach ($name in @('README.md', 'LICENSE', 'LICENSE.zh-CN.md', 'THIRD_PARTY_NOTICES.md')) {
  $src = Join-Path $root $name
  if (Test-Path $src) { Copy-Item $src $outDir -Force }
}

# 使用说明用 UTF-8 BOM，记事本直接打开不乱码
$notePath = Join-Path $outDir ([char]0x4f7f + [char]0x7528 + [char]0x8bf4 + [char]0x660e + '.txt')
$note = @"
Taskcat · 绿色版 v$version
========================================

【运行】
双击「Taskcat.exe」即可，不用安装、不联网（默认不写注册表；开启开机启动时会写入当前用户启动项）。
软件启动后默认只显示系统托盘图标，点击托盘图标可打开主界面。
关闭主窗口不会退出，Taskcat 会继续在桌面右下角托盘里运行。
可在主界面「设置 → 开机启动」中开启登录系统自动启动。

【新建提醒】
点右上角「新建提醒」，起个名字，选方式：
  · 仅一次   —— 指定日期时间，到点提醒一次
  · 每天     —— 指定每天几点
  · 间隔提醒 —— 每隔 N 分钟 / 小时 / 天，可设置开始时间
勾选「只在法定工作日提醒」会自动跳过周末和国家法定节假日，
并正确处理官方调休上班日；新一年的放假安排可在「系统设置」里手动补。

【弹出提醒】
到点会循环播放默认提示音（三星口哨声），提醒卡片上可以直接点：
  · 打开主界面   —— 打开提醒列表并关闭悬浮窗
  · 稍后提醒（默认“半小时后叫我”）—— 按系统设置里自定义的分钟数后再提醒一次
  · 已完成       —— 关闭本次提醒（间隔提醒从此时重新计时）
  · 卡片/小猫以外的透明区域会自动鼠标穿透，不挡住后面的桌面点击
右上角的小喇叭可对本次提醒静音，再点一次恢复；关闭悬浮窗后声音停止。
提示音音量可在主界面「设置 → 提示音音量」中调节。

【跳过提醒】主界面每条提醒卡片上有「跳过本次」按钮，提醒前已经完成时可点它跳过这一次（一次性提醒会停用并保留，每天/间隔提醒顺延到下一次）。

【倒计时】
在主界面点「新建倒计时」，填写标题和时/分/秒后，桌面会出现深色倒计时悬浮窗：
  · 悬浮窗可按住空白处/时间区域拖动到任意位置
  · ▶ / ⏸ 开始或暂停，↺ 复位到设定时长
  · 暂停或复位后点击悬浮窗上的时间可直接调整时/分/秒（支持滚轮、上下键微调，回车保存，Esc 取消）
  · 倒计时结束时悬浮窗会重新显示并循环播放默认提示音，点复位、重新开始或右上角 × 停止
  · 右上角 × 只隐藏悬浮窗，倒计时仍在后台继续；完成后会再次弹出
  · 悬浮窗右上角可点击「收为小圆图标」手动缩小，小圆图标靠近桌面边缘会自动贴边，单击展开或按住拖动换位置
  · 左上角按钮可打开主界面；主界面「我的倒计时」列表可以开始/暂停、复位、编辑、删除或重新显示悬浮窗

【猫咪出现】
到点后一只会动的小猫从屏幕指定位置弹出，鼠标移入会暂停并显示关闭按钮。
出现位置可在「系统设置」里选择（左上/上中/右上/左中/居中/右中/左下/下中/右下）。
想先看效果，点「预览猫咪」。

【托盘】
右键托盘图标：打开提醒列表 / 新建提醒 / 测试悬浮提醒 / 退出 Taskcat。
左键单击托盘图标：打开提醒列表。

【数据】
提醒记录、显示位置、自定义节假日都保存在本机应用数据目录，
不会上传网络，不需要账号。

【运行环境】
Windows 10 / 11 64 位，需要系统已安装 WebView2 Runtime
（Win10 / Win11 一般自带；若提示缺少，安装微软 WebView2 Runtime 后重开即可）。

【关于】
点主窗口右上角「关于」可查看版本、开源许可（MIT）与第三方声明。
软件由蓝胖子提供，作者 ilpz。
"@
[System.IO.File]::WriteAllText($notePath, $note, [System.Text.UTF8Encoding]::new($true))

if (Test-Path $zipPath) { Remove-Item $zipPath -Force }
Compress-Archive -Path $outDir -DestinationPath $zipPath -Force

Write-Host "绿色版目录：$outDir"
Get-ChildItem $outDir | ForEach-Object { Write-Host ('  ' + $_.Name + '  ' + [math]::Round($_.Length / 1MB, 2) + ' MB') }
Write-Host "压缩包：$zipPath  $([math]::Round((Get-Item $zipPath).Length / 1MB, 2)) MB"
