# Prisjam

[English](README.md)

一个在本机运行的乐手练习工具。导入一首歌，在你自己的电脑上把它分成鼓、贝斯、人声、吉他、钢琴和其他六个分轨，静音你要练的那一轨，然后跟着弹。Prisjam 会找出节拍、小节、速度、调性、和弦和段落，并标在波形上，你可以直接在 App 里循环某一段、放慢速度或者变调。所有处理都在本机完成，不上传任何东西。

![Prisjam 界面：歌曲已分成六个分轨，上方是和弦行和小节标尺](docs/images/screenshot-light-zh-CN.png)

<details>
<summary>深色外观和英文界面</summary>

![深色外观](docs/images/screenshot-dark-en-US.png)
![英文界面](docs/images/screenshot-light-en-US.png)

</details>

## 功能

- **分轨。** 用 HTDemucs 把歌曲分成六个分轨。可选模型可以重做贝斯或吉他，串音更少；还能把吉他再分成主音和节奏。
- **节拍、小节、速度和调性。** 每条分轨上方都有小节标尺，显示小节号和拍号。
- **和弦。** 和弦行与小节对齐，点击和弦即可修改。和弦会跟随变调和每首歌单独设置的变调夹。
- **扒音符和六线谱。** 扒出吉他、贝斯和钢琴分轨的音符（Basic Pitch），在分轨上以钢琴卷帘显示；吉他和贝斯还能显示为六线谱，每个音都配好弦和品。可存成 MIDI 或 Guitar Pro 5 文件。
- **段落。** 找出歌曲中重复的部分并标注（段落 A、段落 B 等）。单击跳转，双击循环，也可以重命名、添加和拖动。
- **练习。** A-B 循环、变速、变调、预备拍和键盘快捷键。MIDI 踏板或控制器可以绑定到任意操作。
- **外观和语言。** 浅色、深色或跟随系统；中文或英文。

计划中：循环时逐步提速、跟随歌曲的节拍器、乐谱跟随、调音器。

## 状态

项目还在早期。macOS（Apple Silicon）和 Windows 的测试版在 [Releases](https://github.com/beyond009/prisjam/releases) 页面；安装包没有签名，打开方法见发布说明。也可以从源码构建（见下文）。主要在 macOS（Apple Silicon）上开发；CI 会在 Windows 和 macOS 上构建并做冒烟测试，并核对两个平台的结果一致；Linux 还没试过。

模型通过 ONNX Runtime 在 CPU 上运行，或在 macOS 上通过 CoreML 使用 Apple GPU。除模型导出外全部是 Rust；界面是 Tauri v2 里的 React。

## 构建和运行

需要 Rust（版本固定在 `rust-toolchain.toml`，rustup 会自动安装）、Node.js 22 和 pnpm。

```sh
scripts/dev.sh
```

它会安装界面依赖、启动 Vite 开发服务器，并运行 App 的 debug 构建。第一次启动时 App 会提示下载分轨模型（115 MB）；其他模型是可选的，在 设置 → 模型 里。

在中国大陆：`CARGO_MIRROR=rsproxy scripts/dev.sh` 会通过 rsproxy.cn 下载 crate；`pnpm config set registry https://registry.npmmirror.com` 可以加快界面依赖的安装。在 App 里，设置 → 模型 → 下载来源 可以把模型下载切换到 hf-mirror.com。

在 macOS 上，曲库存放在 `~/Library/Application Support/dev.prisjam.app/library`。

### 不编译 Rust，只看界面

`cd app && pnpm dev`，然后在浏览器里打开 http://localhost:1420。在 Tauri 之外，界面使用假数据（`app/src/devMock.ts`），所以调整布局不需要编译 Rust。

## 模型

App 从 [huggingface.co/d0d0d9/prisjam-models](https://huggingface.co/d0d0d9/prisjam-models) 下载模型。这些模型用 `tools/model-lab` 里的脚本转成了 ONNX（权重相同，没有重新训练）。那里只托管许可允许分发的模型；另外两个可以在 设置 → 模型 里从你已有的文件添加。

| 模型 | 用途 | 作者 | 许可 | 可下载 |
|---|---|---|---|---|
| [HTDemucs 6s](https://github.com/facebookresearch/demucs) | 分轨（必需） | Alexandre Défossez / Meta AI | MIT | 是 |
| [HTDemucs ft，贝斯](https://github.com/facebookresearch/demucs) | 更好的贝斯 | Alexandre Défossez / Meta AI | MIT | 是 |
| [Beat This!](https://github.com/CPJKU/beat_this) | 节拍、小节、速度、调性 | Foscarin, Schlüter, Widmer / JKU Linz | MIT | 是 |
| [Large-Vocabulary Chord Recognition](https://github.com/music-x-lab/ISMIR2019-Large-Vocabulary-Chord-Recognition) | 和弦 | Jiang, Chen, Li, Xia / Music X Lab | MIT | 是 |
| [Mel-Band RoFormer 吉他](https://huggingface.co/becruily/mel-band-roformer-guitar) | 更好的吉他 | becruily | 允许非商业使用，无许可文件 | 是，从作者页面下载 |
| [Mel-Band RoFormer 主音/节奏吉他](https://huggingface.co/listra92/MyModels) | 主音和节奏吉他 | listra92 | OpenRAIL++（作者仓库中声明） | 是，从作者页面下载 |

后两个模型我们只托管网络结构（不含权重）：应用从作者自己的 Hugging Face 页面下载权重，核对固定的 SHA-256 后在你的电脑上完成安装（`crates/infer/src/torch_ckpt.rs` 读取检查点时不会执行其中任何 pickle 代码）。向这两位作者申请授权的信件在 `docs/model-permission-requests.md`。为导出模型而引入的第三方代码在 `tools/model-lab/vendor/`，每份都附带许可和 NOTICE。

## 开发

目录结构、测试命令，以及与 PyTorch 对比的检查，见 [英文 README](README.md#layout)。

## 许可

Prisjam 的代码可任选 [Apache License 2.0](LICENSE-APACHE) 或 [MIT](LICENSE-MIT) 授权。模型不在本仓库中，各自沿用原有许可（见上文“模型”）。

音色台内置的音箱模型和箱体脉冲响应（`app/src-tauri/tones/`）来自 TONE3000 的开源库 [nam-wasm](https://github.com/tone-3000/nam-wasm)，按 MIT 许可使用，详见该文件夹的 README。

除非你另行声明，你提交的贡献都按上述双许可授权，不附加其他条款。
