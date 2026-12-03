<p align="center">
  <img src="docs/images/Comment.png" width="112" alt="携程酒店价格监控 (Rust)" />
</p>

<h1 align="center">HotelPriceMonitor-rs</h1>

<p align="center">
  面向 Windows 10 / 11 的纯 Rust 原生携程酒店房价查询、走势记录与降价提醒工具
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-yellow.svg" alt="License: MIT" /></a>
  <img src="https://img.shields.io/badge/Platform-Windows%2010%20%2F%2011-0078D4.svg" alt="Platform" />
  <img src="https://img.shields.io/badge/Rust-2021-DEA584.svg" alt="Rust" />
  <img src="https://img.shields.io/badge/UI-Direct2D%20%2F%20WinUI%203%20Style-0067C0.svg" alt="UI" />
</p>

<p align="center">
  <a href="https://github.com/Liu233c/HotelPriceMonitor-rs/releases">Releases 下载</a> ·
  <a href="https://github.com/Liu233c/HotelPriceMonitor">原 C# / WinUI 3 项目</a> ·
  <a href="https://github.com/Liu233c/HotelPriceMonitor-rs/issues">问题反馈</a>
</p>

> **非官方声明**：本项目为第三方开源桌面工具，与携程集团（Trip.com Group）无任何隶属或合作关系；“携程”及相关商标归其权利人所有。

---

## 简介

**HotelPriceMonitor-rs** 是 [HotelPriceMonitor](https://github.com/Liu233c/HotelPriceMonitor)（原 C# / WinUI 3 版本）的纯 Rust 原生 Windows 重写版本，基于 Win32 + Direct2D / DirectWrite / DirectComposition + WebView2 构建单文件绿色可执行程序，兼顾轻量体积与 WinUI 3 视觉体验：

- 按酒店名称或 ID 检索房型、床型/面积/楼层/窗型/特色标签（如城景、浴缸等）与实时报价，自动保留最近搜索记录
- 将关注的房型加入监控列表，按自定义分钟间隔自动轮询，并支持随时点击「立即刷新」
- 记录每次价格采样并绘制走势折线图，单独归档每次降价记录并支持导出 CSV
- 价格低于预期阈值或售罄房型重新有房时，通过 Windows 系统通知（支持自定义提示音与房型大图）、任务栏角标或 Gotify 发送提醒
- 支持多携程账号保存与一键切换，所有账号 Cookie、配置及历史数据均仅保留在本机

---

## 界面预览

### 查找房型

![查找房型：搜索酒店、查看房型与价格](docs/images/screenshot-find-rooms.png)

### 价格监控

![价格监控：价格曲线、预期价格与检测间隔](docs/images/screenshot-monitor.png)

### 消息推送

![消息推送：Windows 通知与 Gotify 设置](docs/images/screenshot-push.png)

> 截图中展示的酒店、价格与账号信息仅作示意。

---

## 主要功能

| 模块 | 说明 |
| --- | --- |
| **酒店检索与房型展示** | 支持酒店名称联想或直接输入酒店 ID，自动缓存最近 3 条搜索记录；展示房型多图切换、规格摘要及特色标签 |
| **房型监控与立即刷新** | 支持同时关注多个酒店房型及售罄有房提醒并独立设定预期价格；已登录状态下可随时手动触发「立即刷新」 |
| **价格曲线与降价历史** | 原生绘制价格走势图并标注目标价线与悬停时间；单独记录原价、现价与降幅，支持导出 CSV |
| **多账号保存与切换** | 支持在内嵌 WebView2 浏览器中登录并保存多个携程账号，在「账号管理」或左下角账号栏一键切换对比会员价 |
| **系统托盘与多通道提醒** | 支持 Windows Toast 通知、自定义音频提醒、Gotify 推送与任务栏角标；可最小化至托盘后台监控并由托盘菜单启停 |
| **代理与外观设置** | 可选 HTTP / HTTPS 代理池（支持用户名密码，轮询 / 随机 / 故障转移）；支持浅色 / 深色 / 跟随系统主题及中英文切换 |

---

## 下载与运行

- **GitHub Releases**：前往 [Releases 页面](https://github.com/Liu233c/HotelPriceMonitor-rs/releases) 下载单文件 `hotel-price-monitor.exe` 即可直接运行（无需安装 .NET 或 Windows App Runtime）。
- **环境要求**：Windows 10 1809（Build 17763）及以上系统（推荐 Windows 11），x64 架构，已安装 Microsoft Edge WebView2 Runtime（Windows 11 默认内置）。

---

## 数据与隐私

所有运行数据均保存在当前用户的本地目录中（与原版保持兼容）：

```text
%LOCALAPPDATA%\HotelPriceMonitor\
├─ settings.json               应用外观、语言、间隔、推送及窗口状态设置
├─ ctrip-accounts.dat          已保存的多账号会话与 Cookie（DPAPI 加密）
├─ watched-rooms.json          已关注房型列表与历史价格采样
├─ price-drops.json            降价历史记录
├─ recent-hotel-searches.json  最近搜索的酒店（最多 3 条）
├─ proxies.json                代理池配置
├─ CtripWebView\               内嵌 WebView2 浏览器数据目录
└─ Logs\                       运行日志与错误报告
```

- **本地优先**：不设开发者后台服务器，不上传任何账号凭据、监控列表或价格历史。
- **零第三方追踪**：不含广告、埋点统计或遥测 SDK。

---

## 从源码构建

### 构建环境

- Windows 10 / 11（x64）
- [Rust 工具链](https://rustup.rs/)（`stable-x86_64-pc-windows-msvc`）

### 编译运行

```powershell
git clone https://github.com/Liu233c/HotelPriceMonitor-rs.git
cd HotelPriceMonitor-rs

# 调试运行
cargo run

# 发布构建（产物位于 target\release\hotel-price-monitor.exe）
cargo build --release
```

---

## 许可证与免责声明

- 本项目基于 [MIT License](LICENSE) 开源（`Copyright (c) 2026 Liu233c`）。
- 软件按“现状”提供，不作任何明示或暗示的担保；因第三方网页或接口变更导致的可用性波动，以及使用本工具产生的一切风险由使用者自行承担。
