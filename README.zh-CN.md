<p align="center">
  <img src="docs/images/icon.png" width="96" height="96" alt="">
</p>

<h1 align="center">Prisjam</h1>

<p align="center">
  把一首歌拆成各个乐器，静音你要练的那一轨，跟着弹。<br>
  谱子、音色台和循环练习都在一个 App 里，全部在你自己的电脑上完成。
</p>

<p align="center">
  <a href="https://github.com/beyond009/prisjam/releases/latest"><img alt="最新版本" src="https://img.shields.io/github/v/release/beyond009/prisjam?label=release&color=8a6a3a"></a>
  <img alt="macOS 和 Windows" src="https://img.shields.io/badge/macOS%20(Apple%20Silicon)%20%7C%20Windows-5b6e78">
  <a href="#许可"><img alt="MIT 或 Apache-2.0" src="https://img.shields.io/badge/licence-MIT%20%2F%20Apache--2.0-6b7a5a"></a>
</p>

<p align="center">
  <a href="https://github.com/beyond009/prisjam/releases/latest"><b>下载</b></a>
  &nbsp;&nbsp;|&nbsp;&nbsp;
  <a href="README.md">English</a>
</p>

<img src="docs/images/screenshot-light-zh-CN.png" alt="歌曲已分成六个分轨，波形上方是和弦行和小节标尺">

所有处理都在本机完成，不上传任何东西。分轨、找节拍和和弦、扒音符的模型都在你的电脑上运行（CPU，或在 macOS 上通过 CoreML 使用 Apple GPU）。

## 跟着录音弹

导入 mp3、m4a、flac、wav 或 ogg 文件。Prisjam 会把它分成**六个分轨**（鼓、贝斯、人声、吉他、钢琴和其他），并找出**节拍、小节、速度、调性、和弦和段落**，标在波形上，弹到哪里一目了然。

- 每个分轨都可以静音、独奏或调小音量。
- 单击段落跳转，双击循环。段落可以重命名、添加和拖动。
- 点一下就能改和弦。和弦会跟随变调和每首歌单独设置的变调夹。
- 可选模型可以重做贝斯或吉他，串音更少；还能把吉他再分成主音和节奏。

## 看谱、听谱、改谱

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/tab-page-zh-dark.png">
  <img src="docs/images/tab-page-zh-light.png" alt="谱面：上方是和弦图，下面两个声部上下对齐显示">
</picture>

- **从歌里扒谱。** 扒出吉他、贝斯、钢琴和鼓分轨的音符；吉他和贝斯还会写成六线谱，每个音都配好弦和品。
- **打开谱子文件。** 支持 Guitar Pro 文件（GP3、GP4、GP5、.gpx、.gp），也可以在 App 里直接搜索 [gprotab.net](https://gprotab.net/)。下载的谱子会和录音对齐，各声部自动对应到分轨。这些谱子由该站用户分享，仅供个人学习；App 会注明每份谱子的来源。
- **像纸谱一样看。** 六线谱按行排版，带节奏、技巧、反复和段落，并跟随播放位置。可以把几个声部放在同一页上下对齐，和弦图显示在谱面上方。能打印，也能存成 PDF。
- **每个声部都能听。** 每个声部可以用内置的 SoundFont 音色（钢弦、清音和失真吉他、贝斯和一套鼓）播放，也可以接下面的音色台。
- **用键盘改谱。** 品格、弦、时值、推弦、滑音、击勾弦、闷音、揉弦、倚音、震音拨弦、扫弦和摇把，都能撤销。可以存成 Guitar Pro 5 或 MIDI。

## 接上音色台

<img src="docs/images/rig-zh.png" alt="音色台：吉他、过载、音箱、箱体、延迟和房间">

每个吉他或贝斯声部都有自己的效果器板、音箱和箱体。14 种效果器（噪声门、压缩、增益、过载、失真、法兹、哇音、均衡、合唱、镶边、相位、颤音、延迟和混响），内置音箱有清音、轻失真、高增益和贝斯四种音色，箱体前的话筒位置可以拖动。效果器可以拖动排序，延迟可以跟随速度。

想要真实音箱的声音，可以加载 [NAM](https://www.neuralampmodeler.com/) 音箱模型和箱体脉冲响应。App 自带五个音箱模型和两个箱体，还可以不离开 App 直接在 [TONE3000](https://www.tone3000.com/) 上找更多。

## 练习

- A-B 循环，速度 25% 到 150%，上下各一个八度的变调，以及预备拍。
- 每拍都响的节拍器，以及每循环一遍就提一点速的速度训练器。
- 所有操作都有键盘快捷键。MIDI 踏板或控制器可以绑定到任意操作。
- 可以导出你正在听的分轨、六线谱或 MIDI。
- 浅色、深色或跟随系统；中文或英文。

## 下载

**macOS（Apple Silicon）**和 **Windows（x64）**的测试版在 [Releases](https://github.com/beyond009/prisjam/releases/latest) 页面。Linux 还没试过。

### macOS

Prisjam 支持 Apple 芯片的 Mac（M1 及以后）。三种安装方式任选一种：

- **Homebrew**，之后可以直接升级：

  ```sh
  brew install --cask beyond009/tap/prisjam
  ```

- **在终端里粘贴一行**，不需要 Homebrew。它会下载最新版，用 GitHub 给出的 SHA-256 校验，装进“应用程序”并打开；以后再运行一次就是升级。

  ```sh
  curl -fsSL https://github.com/beyond009/prisjam/releases/latest/download/install-macos.sh | bash
  ```

  在中国大陆下载慢的话，可以加一个 GitHub 下载镜像：`curl -fsSL … | PRISJAM_MIRROR=https://ghfast.top/ bash`。校验值仍然从 GitHub 获取，镜像换不了文件。

- **磁盘映像**。下载 `Prisjam_<版本>_aarch64.dmg`，打开后把 Prisjam 拖到“应用程序”。App 还没有用 Apple 开发者账号签名，所以第一次打开时 macOS 会说无法验证 Prisjam：先点**完成**，再打开**系统设置 → 隐私与安全性**，滚到下方提到 Prisjam 被阻止的那一行，点**仍要打开**。只需要做一次。

  macOS 14 及更早的版本，在“应用程序”里右键点 Prisjam，选**打开**即可。

### Windows

运行 `Prisjam_<版本>_x64-setup.exe`。如果 SmartScreen 拦截，点**更多信息 → 仍要运行**。

### 第一次启动

第一次启动时 App 会提示下载分轨模型（115 MB）；其他模型是可选的，在 设置 → 模型 里。在中国大陆，设置 → 模型 → 下载来源 可以把模型下载切换到 hf-mirror.com。

在 macOS 上，曲库存放在 `~/Library/Application Support/dev.prisjam.app/library`。

## 从源码构建

需要 Rust（版本固定在 `rust-toolchain.toml`，rustup 会自动安装）、Node.js 22 和 pnpm。

```sh
scripts/dev.sh
```

它会安装界面依赖、启动 Vite 开发服务器，并运行 App 的 debug 构建。在中国大陆：`CARGO_MIRROR=rsproxy scripts/dev.sh` 会通过 rsproxy.cn 下载 crate；`pnpm config set registry https://registry.npmmirror.com` 可以加快界面依赖的安装。

不编译 Rust、只改界面：`cd app && pnpm dev`，然后在浏览器里打开 http://localhost:1420。在 Tauri 之外，界面使用假数据（`app/src/devMock.ts`）。

除模型导出外全部是 Rust；界面是 Tauri v2 里的 React。CI 会在 Windows 和 macOS 上构建并做冒烟测试，并核对两个平台的结果一致。目录结构、与 PyTorch 的对比检查和性能数据见 [docs/development.md](docs/development.md)（英文）。

## 模型

App 从 [huggingface.co/d0d0d9/prisjam-models](https://huggingface.co/d0d0d9/prisjam-models) 下载模型。这些模型用 `tools/model-lab` 里的脚本转成了 ONNX（权重相同，没有重新训练）。

| 模型 | 用途 | 作者 | 许可 | 可下载 |
|---|---|---|---|---|
| [HTDemucs 6s](https://github.com/facebookresearch/demucs) | 分轨（必需） | Alexandre Défossez / Meta AI | MIT | 是 |
| [HTDemucs ft，贝斯](https://github.com/facebookresearch/demucs) | 更好的贝斯 | Alexandre Défossez / Meta AI | MIT | 是 |
| [Beat This!](https://github.com/CPJKU/beat_this) | 节拍、小节、速度、调性 | Foscarin, Schlüter, Widmer / JKU Linz | MIT | 是 |
| [Large-Vocabulary Chord Recognition](https://github.com/music-x-lab/ISMIR2019-Large-Vocabulary-Chord-Recognition) | 和弦 | Jiang, Chen, Li, Xia / Music X Lab | MIT | 是 |
| [Basic Pitch](https://github.com/spotify/basic-pitch) | 音符 | Bittner, Bosch, Rubinstein, Meseguer-Brocal, Ewert / Spotify | Apache-2.0 | 是 |
| [ADTOF](https://github.com/MZehren/ADTOF) | 鼓 | Zehren, Alunno, Bientinesi；PyTorch 转换：Xavier Riley | CC BY-NC-SA 4.0 | 是 |
| [Mel-Band RoFormer 吉他](https://huggingface.co/becruily/mel-band-roformer-guitar) | 更好的吉他 | becruily | 允许非商业使用，无许可文件 | 是，从作者页面下载 |
| [Mel-Band RoFormer 主音/节奏吉他](https://huggingface.co/listra92/MyModels) | 主音和节奏吉他 | listra92 | OpenRAIL++（作者仓库中声明） | 是，从作者页面下载 |

后两个模型我们只托管网络结构（不含权重）：App 从作者自己的 Hugging Face 页面下载权重，核对固定的 SHA-256 后在你的电脑上完成安装（`crates/infer/src/torch_ckpt.rs` 读取检查点时不会执行其中任何 pickle 代码）。向这两位作者申请授权的信件在 `docs/model-permission-requests.md`。为导出模型而引入的第三方代码在 `tools/model-lab/vendor/`，每份都附带许可和 NOTICE。

## 许可

Prisjam 的代码可任选 [Apache License 2.0](LICENSE-APACHE) 或 [MIT](LICENSE-MIT) 授权。模型不在本仓库中，各自沿用原有许可（见上文“模型”）。

随 App 附带的内容也沿用各自的许可：

- 音箱模型和箱体脉冲响应（`app/src-tauri/tones/`）来自 TONE3000 的开源库 [nam-wasm](https://github.com/tone-3000/nam-wasm)，按 MIT 许可使用。
- SoundFont 音色（`app/src-tauri/sounds/`）截取自 S. Christian Collins 的 [GeneralUser GS](https://www.schristiancollins.com/generaluser)，按其许可使用。

详见各文件夹里的 README。

除非你另行声明，你提交的贡献都按上述双许可授权，不附加其他条款。
