// Interface language: English source strings, looked up in a Chinese table.
//
//   t("Loop again")                      -> "再次循环"
//   t("Pass {n} at {speed}.", { n, speed }) -> "第 3 遍，速度 80%。"
//
// The English text is the key, so a string missing from ZH just shows in English.
// "system" follows the OS language; switching takes effect at once (components
// that call useLang() re-render). Pattern mirrors theme.ts.
import { invoke } from "@tauri-apps/api/core";
import { cloneElement, isValidElement, useSyncExternalStore, type ReactNode } from "react";

export type LangPref = "system" | "zh" | "en";
export type Lang = "zh" | "en";

const KEY = "prisjam.lang";
const EVENT = "prisjam-lang";

export function getLangPref(): LangPref {
  const v = localStorage.getItem(KEY);
  return v === "zh" || v === "en" ? v : "system";
}

// The OS languages, from the Rust side when running in the app (on macOS the webview reports
// only the app's own localisation); the browser's otherwise (dev mock).
let osLocales: readonly string[] = navigator.languages?.length ? navigator.languages : [navigator.language];

function systemLang(): Lang {
  // the first language Prisjam has decides: Chinese, or English for anything else
  const first = osLocales.find((l) => /^(zh|en)\b/i.test(l));
  return first?.toLowerCase().startsWith("zh") ? "zh" : "en";
}

/** Call once before the first render: asks the OS for its languages, then applies. */
export async function initLang() {
  if ("__TAURI_INTERNALS__" in window) {
    try {
      const l = await invoke<string[]>("system_locales");
      if (l.length) osLocales = l;
    } catch {
      // an older backend without the command: keep the webview's answer
    }
  }
  applyLang();
}

let current: Lang = resolve();

function resolve(): Lang {
  const p = getLangPref();
  return p === "system" ? systemLang() : p;
}

export function setLangPref(p: LangPref) {
  if (p === "system") localStorage.removeItem(KEY);
  else localStorage.setItem(KEY, p);
  applyLang();
}

/** Call once at startup (main.tsx), and again whenever the preference changes. */
export function applyLang() {
  current = resolve();
  // lang decides the CJK fallback font (PingFang SC rather than a Japanese face)
  document.documentElement.lang = current === "zh" ? "zh-Hans" : "en";
  window.dispatchEvent(new Event(EVENT));
}

window.addEventListener("languagechange", () => getLangPref() === "system" && applyLang());

export const lang = (): Lang => current;

/** Re-renders the calling component when the language changes; returns it. */
export function useLang(): Lang {
  return useSyncExternalStore(
    (cb) => {
      window.addEventListener(EVENT, cb);
      return () => window.removeEventListener(EVENT, cb);
    },
    () => current,
  );
}

export const IS_MAC = /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);

/** Key names for this platform: off the Mac, "⌘O" reads "Ctrl+O" and "hold ⌘" reads "hold Ctrl". */
export const keys = (s: string) => (IS_MAC ? s : s.replace(/⌘(?=\S)/g, "Ctrl+").replace(/⌘/g, "Ctrl"));

export function t(en: string, vars?: Record<string, string | number>): string {
  const s = keys((current === "zh" && ZH[en]) || en);
  return vars ? s.replace(/\{(\w+)\}/g, (m, k) => (k in vars ? String(vars[k]) : m)) : s;
}

/** Like t, but {name} placeholders can be elements: tn("Press {k} to mark", { k: <kbd>M</kbd> }). */
export function tn(en: string, nodes: Record<string, ReactNode>): ReactNode[] {
  const s = keys((current === "zh" && ZH[en]) || en);
  return s.split(/(\{\w+\})/).map((part, i) => {
    const m = part.match(/^\{(\w+)\}$/);
    const node = m && m[1] in nodes ? nodes[m[1]] : part;
    return isValidElement(node) ? cloneElement(node, { key: i }) : node;
  });
}

/** English plural helper for strings whose Chinese has no plural: plural(n, "stem", "stems"). */
export const plural = (n: number, one: string, many: string) => (n === 1 ? one : many);

// Terms: stem 分轨 · split 分离 · loop 循环 · section 段落 · count-in 预备拍 · solo 独奏 ·
// mute 静音 · full mix 原曲 · pickup 弱起 · semitone 半音 · key 调 · bar 小节 · beat 拍 ·
// chord 和弦 · capo 变调夹.
const ZH: Record<string, string> = {
  // settings
  Settings: "设置",
  Appearance: "外观",
  Splitting: "分离",
  "Foot pedal": "踏板",
  Models: "模型",
  Language: "语言",
  "Match the system": "跟随系统",
  Light: "浅色",
  Dark: "深色",
  Colours: "配色",
  "Match the system switches between light and dark with your computer.": "跟随系统时，会随电脑设置在浅色和深色之间切换。",
  "Close settings": "关闭设置",
  "Close (Esc)": "关闭 (Esc)",
  "The stem splitter isn't installed": "还没有安装分轨模型",
  "Split songs on": "分离时使用",
  "The graphics chip is several times faster. Use the processor if splitting fails.": "显卡快好几倍。如果分离失败，请改用处理器。",
  "Graphics chip": "显卡",
  Processor: "处理器",
  "Split new songs right away": "添加后立即分离",
  "Start separating the stems as soon as a song is added.": "歌曲一添加就开始分离各个分轨。",
  "Keep your hands on the instrument. Page-turner pedals work out of the box; MIDI pedals and controllers work once plugged in. Click Change, then press the pedal.":
    "手不用离开乐器。翻页踏板插上即用；MIDI 踏板和控制器连上后也能用。点“更改”，再踩一下踏板。",
  "Press the pedal or a key": "请踩踏板或按一个键",
  "Not set": "未设置",
  Cancel: "取消",
  Change: "更改",
  Clear: "清除",
  "Clear {label}": "清除“{label}”",
  "Last MIDI message: {msg} from {port}.": "最近的 MIDI 消息：{msg}，来自 {port}。",
  "CC {n} = {v}": "CC {n} = {v}",
  "note {n}": "音符 {n}",
  "MIDI {kind} {n}": "MIDI {kind} {n}",
  "MIDI {kind} {n}, channel {ch}": "MIDI {kind} {n}，通道 {ch}",
  note: "音符",

  // pedal actions
  "Play or pause": "播放 / 暂停",
  "Back to the loop or section start": "回到循环或段落开头",
  "Previous section": "上一段",
  "Next section": "下一段",
  "Loop on or off": "开关循环",
  Slower: "减速",
  Faster: "加速",

  // stems
  Drums: "鼓",
  Bass: "贝斯",
  Vocals: "人声",
  Guitar: "吉他",
  "Lead gtr": "主音吉他",
  "Rhythm gtr": "节奏吉他",
  Piano: "钢琴",
  Other: "其他",
  "Full mix": "原曲",
  "{n} stems": "{n} 个分轨",
  "Mute {label}": "静音{label}",
  "Solo {label}": "独奏{label}",
  "{label} volume": "{label}音量",
  Mute: "静音",
  Solo: "独奏",
  "Mute (Shift+{key})": "静音 (Shift+{key})",
  "Solo ({key})": "独奏 ({key})",
  "Double-click to reset": "双击复位",

  // sections
  Sections: "段落",
  Intro: "前奏",
  Verse: "主歌",
  "Pre-chorus": "导歌",
  Chorus: "副歌",
  Bridge: "桥段",
  Breakdown: "间奏",
  Outro: "尾奏",
  "Section {n}": "段落 {n}",
  "{label}. Click to jump, double-click to loop, right-click to rename.": "{label}。单击跳转，双击循环，右键改名。",
  "Drag to move where this section starts": "拖动可调整这一段的起点",
  "Section name": "段落名称",
  "Song position": "播放位置",

  // practice bar
  "Stop looping (L)": "停止循环 (L)",
  "Loop again (L)": "再次循环 (L)",
  "Set a loop": "设置循环",
  "Stop looping": "停止循环",
  "Loop again": "再次循环",
  Loop: "循环",
  "Loop a passage": "循环一段",
  "The buttons move by one beat. ": "按钮每次移动一拍。",
  "Loop the next 4 bars": "循环接下来 4 小节",
  "Loop the next 8 seconds": "循环接下来 8 秒",
  "bar {bar}": "第 {bar} 小节",
  "bar {bar}, beat {beat}": "第 {bar} 小节第 {beat} 拍",
  "Speed (, and . change it)": "速度（, 和 . 调节）",
  Speed: "速度",
  "Speed up as I loop": "循环时逐步加速",
  "Set a loop to start. Each time round counts as a pass.": "先设置一个循环。每循环一次算一遍。",
  "Reached {speed}.": "已达到 {speed}。",
  "Pass {n} at {speed}. Next step after {left} more.": "第 {n} 遍，速度 {speed}。再练 {left} 遍提速。",
  "Pitch (↑ and ↓ change it)": "音高（↑ 和 ↓ 调节）",
  Pitch: "音高",
  "Original key": "原调",
  "+{n} semitone": "+{n} 个半音",
  "+{n} semitones": "+{n} 个半音",
  "−{n} semitone": "−{n} 个半音",
  "−{n} semitones": "−{n} 个半音",
  "Count-in (C turns it on or off)": "预备拍（C 开关）",
  "Count-in": "预备拍",
  "Count me in before playing": "播放前先数拍",

  // models
  "{title} is ready.": "{title} 已就绪。",
  "Could not download {title}: {msg}": "无法下载 {title}：{msg}",
  "Could not add {title}: {msg}": "无法添加 {title}：{msg}",
  "Removed {title}.": "已移除 {title}。",
  "Could not remove {title}: {msg}": "无法移除 {title}：{msg}",
  "Downloading the stem splitter… {pct}%": "正在下载分轨模型… {pct}%",
  "Prisjam needs its stem splitter ({size}) before it can split songs.": "Prisjam 需要先下载分轨模型（{size}）才能分离歌曲。",

  // app
  Songs: "歌曲",
  "Could not find the beats and key: {msg}": "无法识别节拍和调性：{msg}",
  "Speeding up to {pct}%.": "提速到 {pct}%。",
  "{title}: split into {n} stems in {secs} s.": "{title}：已分离为 {n} 个分轨，用时 {secs} 秒。",
  "{title}: guitar split into lead and rhythm in {secs} s.": "{title}：吉他已分为主音和节奏，用时 {secs} 秒。",
  "{title}: bass redone in {secs} s.": "{title}：贝斯已重新分离，用时 {secs} 秒。",
  "{title}: guitar redone in {secs} s.": "{title}：吉他已重新分离，用时 {secs} 秒。",
  "Splitting the guitar": "分离吉他",
  "Redoing the bass": "重新分离贝斯",
  "Redoing the guitar": "重新分离吉他",
  "{what} failed: {msg}": "{what}失败：{msg}",
  "Could not add {name}: {msg}": "无法添加 {name}：{msg}",
  "That isn't an audio file. Drop an mp3, wav, flac, m4a or ogg file.": "这不是音频文件。请拖入 mp3、wav、flac、m4a 或 ogg 文件。",
  Audio: "音频",
  '"{title}" and its stems will be deleted from your library. The original file stays where it is.':
    "“{title}”及其分轨将从曲库中删除。原始文件不会动。",
  "Remove song?": "移除这首歌？",
  Remove: "移除",
  Keep: "保留",
  "Loop starts at {time}.": "循环从 {time} 开始。",
  "Loop ends at {time}.": "循环在 {time} 结束。",
  'Marked "{label}" at {time}. Right-click it to rename.': "已在 {time} 标记“{label}”。右键可改名。",
  "The count-in needs the song's tempo, which is still being worked out.": "预备拍需要歌曲速度，还在分析中。",
  Dismiss: "关闭",
  "Drop a song to start practising": "拖入一首歌开始练习",
  Stop: "停止",
  "More actions": "更多操作",
  "Split guitar again": "重新分离吉他",
  "Split guitar into lead and rhythm": "把吉他分成主音和节奏",
  "Zoom out (−). F shows the whole song.": "缩小 (−)。按 F 显示整首歌。",
  "Zoom out": "缩小",
  "Zoom in": "放大",
  Pause: "暂停",
  Play: "播放",
  "Pause (Space)": "暂停 (空格)",
  "Play (Space)": "播放 (空格)",
  "Drop to add to your library": "松开即可添加到曲库",
  "Read from the song without drums.": "根据去掉鼓的歌曲判断。",
  "Read from the full mix; splitting into stems makes it more reliable.": "根据原曲判断；分离分轨后会更准确。",
  "The recording is tuned {n} cents flat of A440.": "录音比 A440 低 {n} 音分。",
  "The recording is tuned {n} cents sharp of A440.": "录音比 A440 高 {n} 音分。",
  Waiting: "等待中",
  Starting: "准备中",
  Saving: "保存中",
  "Waiting for the song before it to finish.": "等待前一首歌处理完。",
  "Getting the bass model ready. The very first time on this computer takes a while.": "正在准备贝斯模型。在这台电脑上第一次运行会慢一些。",
  "Getting the guitar model ready. The very first time on this computer takes a while.": "正在准备吉他模型。在这台电脑上第一次运行会慢一些。",
  "Getting the separation model ready. The very first time on this computer takes about half a minute.":
    "正在准备分离模型。在这台电脑上第一次运行大约需要半分钟。",
  "Saving stems.": "正在保存分轨。",
  "Splitting into stems": "正在分离分轨",
  "Splitting the guitar into lead and rhythm": "正在把吉他分成主音和节奏",
  "Redoing the bass with the better model": "正在用更好的模型重新分离贝斯",
  "Redoing the guitar with the better model": "正在用更好的模型重新分离吉他",
  "{what}: {pct}%.": "{what}：{pct}%。",
  "{what}: {pct}%, about {n} min left.": "{what}：{pct}%，约剩 {n} 分钟。",
  "{what}: {pct}%, about {n} s left.": "{what}：{pct}%，约剩 {n} 秒。",
  "Bar {bar}, beat {beat}": "第 {bar} 小节，第 {beat} 拍",
  Pickup: "弱起",

  // keyboard shortcuts
  "Keyboard shortcuts": "键盘快捷键",
  Playing: "播放",
  "Back to the start of the loop or section": "回到循环或段落开头",
  "Back or forward 5 seconds (with Shift, 1 second)": "后退或前进 5 秒（按住 Shift 为 1 秒）",
  "Back to the start of the song": "回到歌曲开头",
  Practising: "练习",
  "Loop starts here, loop ends here": "循环从这里开始 / 在这里结束",
  "Mark a section at the playhead": "在播放位置标记段落",
  "Previous or next section": "上一段或下一段",
  "Slower or faster by 5%": "减速或加速 5%",
  "Pitch up or down a semitone": "升高或降低一个半音",
  "Count-in on or off": "开关预备拍",
  "Stems and view": "分轨与视图",
  "Solo a stem (with Shift, mute it)": "独奏一个分轨（按住 Shift 为静音）",
  "Clear all solos": "取消所有独奏",
  "Zoom in or out": "放大或缩小",
  "Show the whole song": "显示整首歌",
  "Add songs": "添加歌曲",
  Close: "关闭",
  Space: "空格",

  // keys (prettyKey)
  "{tonic} major": "{tonic} 大调",
  "{tonic} minor": "{tonic} 小调",
  // chords
  Chords: "和弦",
  Capo: "变调夹",
  "Capo {n}": "变调夹 {n}",
  "Capo fret": "变调夹品位",
  "Capo and chord options": "变调夹与和弦选项",
  "Chord options": "和弦选项",
  "No capo": "不用",
  "Chords show the shapes to play with the capo on fret {n}.": "和弦显示的是变调夹夹在第 {n} 品时的按法。",
  "Put on a capo and the chords show the shapes to play above it.": "设置变调夹后，和弦会显示夹上之后的按法。",
  "Work out the chords again": "重新识别和弦",
  "This replaces your corrections.": "这会覆盖你改过的和弦。",
  "Add the Chords model to see the chords.": "添加“和弦”模型后即可看到和弦。",
  "Open Models": "打开模型设置",
  "Working out the chords…": "正在识别和弦…",
  "Zoom in to read the chords": "放大后可看清和弦",
  "The chords could not be worked out.": "无法识别和弦。",
  "{chord}. Click to change, double-click to loop.": "{chord}。单击修改，双击循环。",
  "Chord {chord}": "和弦 {chord}",
  "Chord name": "和弦名",
  "Type a chord such as Am7, G/B, Bbmaj7 or N.C.": "请输入和弦，如 Am7、G/B、Bbmaj7 或 N.C.（无和弦）。",
  "Change it only from the playhead on": "只从播放头处开始改",
  "Play from here": "从这里播放",
  "Remove (the chord before carries on)": "删除（由前一个和弦延续）",

  // added when wiring the components
  "Match the system follows your computer's language.": "跟随系统时与电脑的语言一致。",
  " Downloaded from the author's own page and set up on this computer.": "从作者自己的页面下载，在这台电脑上完成安装。",
  "Prisjam does its listening with these models, on this computer. Only the stem splitter is needed; the rest make particular parts better.":
    "Prisjam 用这些模型在本机分析音频。只有分轨模型是必需的，其他模型能让某些部分效果更好。",
  "Download from": "下载来源",
  Automatic: "自动",
  "Tries Hugging Face first and switches to hf-mirror.com if it can't be reached.": "先尝试 Hugging Face，连不上时自动换用 hf-mirror.com。",
  "Hugging Face": "Hugging Face",
  "Downloads from huggingface.co only.": "只从 huggingface.co 下载。",
  "HF Mirror": "HF 镜像",
  "Downloads from hf-mirror.com only, a copy of Hugging Face that works in mainland China.": "只从 hf-mirror.com 下载，这是在中国大陆可用的 Hugging Face 镜像。",
  Custom: "自定义",
  "Your own server or mirror. Prisjam fetches each file as the address followed by the file name.": "你自己的服务器或镜像。Prisjam 会用“地址 + 文件名”下载每个文件。",
  "Download address": "下载地址",
  "The address must start with https:// or http://.": "地址必须以 https:// 或 http:// 开头。",
  "Every file is checked against its fingerprint, so a wrong server can't install anything else.": "每个文件都会校验指纹，所以错误的服务器装不进别的东西。",

  // models
  "Stem splitter": "分轨模型",
  "Splits a song into vocals, drums, bass, guitar, piano and everything else.": "把歌曲分成人声、鼓、贝斯、吉他、钢琴和其他。",
  "Better bass": "更好的贝斯",
  "Redoes the bass with a model trained only on bass: less bleed from other instruments.": "用专门训练的贝斯模型重新分离贝斯：串音更少。",
  "Better guitar": "更好的吉他",
  "Redoes the guitar with a model trained only on guitar: cleaner, fuller guitar.": "用专门训练的吉他模型重新分离吉他：更干净、更饱满。",
  "Lead and rhythm guitar": "主音与节奏吉他",
  "Splits the guitar into lead and rhythm parts.": "把吉他分成主音和节奏两部分。",
  "Works out the chords, including sevenths, suspended chords and inversions.": "识别和弦，包括七和弦、挂留和弦和转位。",
  "Beats and key": "节拍与调性",
  "Finds the beats, bars, tempo and key, for the bar numbers, loops and count-in.": "识别节拍、小节、速度和调性，用于小节号、循环和预备拍。",
  "ONNX model": "ONNX 模型",
  Required: "必需",
  "Songs can't be split without it.": "没有它就无法分离歌曲。",
  "Delete it?": "要删除吗？",
  Installed: "已安装",
  "Remove {title}": "移除 {title}",
  Download: "下载",
  "Download {size}": "下载 {size}",
  "Add from file…": "从文件添加…",
  "By {author}. Licence: {license}.": "作者：{author}。许可：{license}。",
  " Prisjam can't offer it for download without the author's permission, so add your own converted copy.": "未经作者许可，Prisjam 不能提供下载，请添加你自己转换好的文件。",
  " Not available for download in this build yet.": "这个版本暂时还不能下载。",

  // sections
  "Mark a section at the playhead (M)": "在播放位置标记段落 (M)",
  "Press {key} while listening to mark where the verse, chorus or solo starts.": "边听边按 {key}，标出主歌、副歌或独奏从哪里开始。",
  "Edit {label}": "编辑“{label}”",
  "Section {label}": "段落“{label}”",
  "Loop this section": "循环这一段",

  // timeline
  "Click to move the playhead. Drag across to loop a passage.": "单击移动播放位置。拖过一段即可循环。",
  "Drag to move the loop start": "拖动调整循环起点",
  "Drag to move the loop end": "拖动调整循环终点",
  "{key} solos, Shift+{key} mutes": "{key} 独奏，Shift+{key} 静音",

  // practice bar
  Practice: "练习",
  Starts: "起点",
  Ends: "终点",
  "Move start earlier": "起点提前",
  "Move start later": "起点推后",
  "Move end earlier": "终点提前",
  "Move end later": "终点推后",
  "Drag the loop's edges in the ruler to adjust it. Hold Alt to place them off the beat.": "在标尺上拖动循环边缘来调整。按住 Alt 可以不对齐节拍。",
  "Clear loop": "清除循环",
  "Drag across the ruler above the waves. Or press {i} where the loop should start and {o} where it should end. Double-click a section to loop all of it.":
    "在波形上方的标尺上拖过一段。或者在循环起点按 {i}，终点按 {o}。双击段落可循环整段。",
  "Speeding up as you loop": "循环时逐步加速中",
  "The pitch stays the same at any speed.": "任何速度下音高都不变。",
  "Start slow and get a little faster every few passes.": "从慢速开始，每练几遍就快一点。",
  From: "从",
  "up to": "到",
  adding: "每次加",
  every: "每",
  "{n} pass": "{n} 遍",
  "{n} passes": "{n} 遍",
  "Back to 100%": "恢复 100%",
  "Down a semitone": "降一个半音",
  "Up a semitone": "升一个半音",
  "The song is in {key}.": "这首歌是 {key}。",
  "The song is in {key}. You now hear it in {now}.": "这首歌是 {key}。现在听到的是 {now}。",
  "Down one semitone matches a guitar tuned to E♭. Use it when the recording is tuned differently from your instrument, or to fit a singer's range.":
    "降一个半音相当于吉他调到 E♭。录音和你的乐器定音不同，或要配合歌手音域时可以用。",
  "Back to the original key": "恢复原调",
  "{n} bar": "{n} 小节",
  "{n} bars": "{n} 小节",
  off: "关",
  "Clicks at the song's tempo, {bpm} BPM at this speed. With a loop on, it counts in before every pass, so you have time to get ready.":
    "按歌曲速度打拍，当前速度下为 {bpm} BPM。开着循环时，每遍开始前都会数拍，让你有时间准备。",
  "The count-in needs the song's tempo. It becomes available once the beats have been found.": "预备拍需要歌曲速度，识别出节拍后即可使用。",

  // app
  "Could not work out the chords: {msg}": "无法识别和弦：{msg}",
  "Could not save the chords: {msg}": "无法保存和弦：{msg}",
  "Add song": "添加歌曲",
  "Add songs (⌘O)": "添加歌曲 (⌘O)",
  "Reading audio…": "正在读取音频…",
  "Your songs will appear here.": "你的歌曲会显示在这里。",
  "Drag an audio file onto this window, or choose one. Prisjam splits it into drums, bass, vocals, guitar, piano and the rest, so you can mute your own part and play along.":
    "把音频文件拖到窗口里，或者选择一个。Prisjam 会把它分成鼓、贝斯、人声、吉他、钢琴和其他，你可以静音自己的声部，跟着一起弹。",
  "Choose a song": "选择歌曲",
  "or press {key}": "或按 {key}",
  "Finding the key and tempo…": "正在识别调性和速度…",
  "Not split yet. You are hearing the full mix.": "还没有分离，现在听到的是原曲。",
  "Split again": "重新分离",
  "Redo the bass with the better model": "用更好的模型重新分离贝斯",
  "Redo the guitar with the better model": "用更好的模型重新分离吉他",
  "Remove from library": "从曲库移除",
  Export: "导出",
  "Export audio, tablature or MIDI": "导出音频、吉他谱或 MIDI",
  "Tab (GP5)": "吉他谱 GP5",
  "Choose where to put the files": "选择文件存放的位置",
  "Saved the tablature as a Guitar Pro file.": "吉他谱已存成 Guitar Pro 文件。",
  "Saved the notes as MIDI.": "音符已存成 MIDI。",
  "Saved {n} MIDI files.": "已保存 {n} 个 MIDI 文件。",
  "Could not export: {msg}": "无法导出：{msg}",
  "Finding the notes… They're ready a moment after the song is split.": "正在识别音符……歌曲分离完成后稍等片刻就好。",
  "Tablature and MIDI need the note finder.": "吉他谱和 MIDI 需要音符识别模型。",
  "Could not find the notes of this song.": "无法识别这首歌的音符。",
  "This song has no guitar or bass stem.": "这首歌没有吉他或贝斯音轨。",
  "This song has no stem with notes (guitar, bass or piano).": "这首歌没有可识别音符的音轨（吉他、贝斯或钢琴）。",
  "Add it in Settings": "去设置里添加",
  "One Guitar Pro 5 file with a track per stem, the chord names and the sections.": "一个 Guitar Pro 5 文件，每条音轨一个轨道，带和弦名和段落。",
  "A MIDI file per stem, at the song's tempo.": "每条音轨一个 MIDI 文件，按歌曲速度。",
  "As found: {name}": "自动识别：{name}",
  "The tab was edited or came from a tab file, so it keeps its own tuning.": "这份谱改过或来自谱文件，沿用它自己的调弦。",
  "Standard (E)": "标准（E）",
  "Half step down (E♭)": "降半音（E♭）",
  "Whole step down (D)": "降全音（D）",
  "C♯ Standard": "C♯ 标准",
  "C Standard": "C 标准",
  "Drop {note}": "Drop {note}",
  "What to export": "导出内容",
  Stems: "分轨",
  "Mix as heard": "当前混音",
  Mix: "混音",
  Format: "格式",
  "WAV, 24-bit": "WAV，24 位",
  "FLAC, smaller": "FLAC，更小",
  "Every stem is muted: unmute what you want to hear first.": "所有音轨都静音了：先取消静音你想要的音轨。",
  "The stems you hear, at their volumes, in one file. Speed, pitch and the loop are not applied.":
    "把正在播放的音轨按当前音量混成一个文件。不包含变速、变调和循环。",
  Replace: "替换",
  "{n} of these files are already in the folder “{folder}”. Replace them?": "文件夹“{folder}”里已有其中 {n} 个文件。要替换吗？",
  "Exporting…": "正在导出…",
  "Export…": "导出…",
  "Export {n} files…": "导出 {n} 个文件…",
  "Saved the mix.": "混音已保存。",
  "Saved the stem.": "音轨已保存。",
  "Saved {n} stems.": "已保存 {n} 条音轨。",
  "Turned down {db} dB so it doesn't clip.": "为避免削波，整体降低了 {db} dB。",
  Zoom: "缩放",
  "Zoom in (+)": "放大 (+)",
  "Keyboard shortcuts (?)": "键盘快捷键 (?)",
  "Next most likely: {keys}.": "其次可能是：{keys}。",
  ", ": "、",
  " or {key}": " 或 {key}",
  now: "现在",
  "Transposed up {n} semitones": "升高 {n} 个半音",
  "Transposed down {n} semitones": "降低 {n} 个半音",
  "{bpm} beats per minute (median of {n} beats)": "每分钟 {bpm} 拍（{n} 拍的中位数）",
  "Playing at {pct}% speed": "以 {pct}% 速度播放",
  "{n} beats in most bars": "大部分小节为 {n} 拍",
  "Stems after splitting": "分离后的分轨",
  "Download the stem splitter above, then split the song to mute or solo each part.": "先在上方下载分轨模型，再分离歌曲，就能单独静音或独奏每个声部。",
  "Split the song to mute or solo each part.": "分离歌曲后，就能单独静音或独奏每个声部。",
  "Split into stems": "分离分轨",
  "Loading audio": "正在载入音频",
  Position: "位置",
  Home: "Home",
  "Drag across the ruler to loop a passage; loop edges and section marks snap to the beat unless you hold Alt. Pinch, or hold ⌘ and scroll, over the waves to zoom. A foot pedal can be set up in Settings.":
    "在标尺上拖过一段即可循环；循环边缘和段落标记会对齐节拍，按住 Alt 则不对齐。在波形上双指捏合，或按住 ⌘ 滚动来缩放。踏板可在设置中配置。",
  // automatic sections
  "Part {letter}": "段落 {letter}",
  "Find the sections from the music": "根据音乐自动找段落",
  "Finding the sections…": "正在找段落…",
  "Found {n} sections. Right-click one to rename it.": "找到 {n} 个段落。右键可改名。",
  "Could not find the sections: {error}": "无法找出段落：{error}",
  "Find the sections from the music? This replaces the sections marked now.": "要根据音乐重新找段落吗？这会替换现在标记的段落。",
  "Find sections": "找段落",
  "Keep mine": "保留现有的",
  // notes (piano roll)
  "Show the notes of {label}": "显示{label}的音符",
  "Hide the notes of {label}": "隐藏{label}的音符",
  "Show the notes": "显示音符",
  "Show the waveform": "显示波形",
  "Finding the notes…": "正在扒音符…",
  "Could not find the notes": "没能扒出音符",
  "Could not find the notes: {msg}": "没能扒出音符：{msg}",
  "The note finder isn't installed. Click to add it in Settings.": "还没有安装扒音符模型。点击去设置里添加。",
  MIDI: "MIDI",
  "Note finder": "扒音符",
  "Show as tablature": "显示为六线谱",
  "Hear the tablature of {label}": "试听{label}的谱",
  "Playing the tablature. Click to hear the recording.": "正在播放谱的合成音，点击改回原录音。",
  "Hear the tablature instead of the recording": "用合成音试听谱，代替原录音",
  "0–9 fret · ← → note · ↑ ↓ string · + − . / note value · H P X B V S technique · ⌫ remove · Esc done":
    "0–9 品位 · ← → 音符 · ↑ ↓ 换弦 · + − . / 时值 · H P X B V S 技巧 · ⌫ 删除 · Esc 完成",
  "Undo (⌘Z)": "撤销 (⌘Z)",
  "Redo (⇧⌘Z)": "重做 (⇧⌘Z)",
  "Drop your changes and write the tablature from the notes again": "放弃你的修改，按扒出的音符重新生成谱",
  "Start over": "重新生成",
  "Find a tab online…": "在线查找谱子…",
  "Back to the tabs": "回到谱库",
  "Acoustic guitar": "原声吉他",
  "Distorted guitar": "失真吉他",
  "Rhythm guitar": "节奏吉他",
  "Lead guitar": "主音吉他",
  "Arpeggio guitar": "分解和弦吉他",
  "Called “{name}” in the file": "文件里叫“{name}”",
  "{n} parts": "{n} 个声部",
  "Sections of the app": "应用导航",
  Add: "添加",
  View: "视图",
  "Stems (T)": "分轨 (T)",
  "The tablature as a page (T)": "谱面 (T)",
  "Heard from the {stem} stem": "听的是{stem}分轨",
  "Not matched to a stem": "没有对应的分轨",
  "No tablature for this song yet": "这首歌还没有谱",
  "Find a tab on gprotab.net and it is lined up with the recording, or let Prisjam work out the guitar and bass notes and write the tab itself.": "可以在 gprotab.net 找一份谱，自动和录音对齐；也可以让 Prisjam 扒出吉他和贝斯的音符，自己写出谱来。",
  "Open the tab library": "打开谱库",
  "Show the notes in the stems": "在分轨里显示音符",
  Parts: "声部",
  Tuning: "调弦",
  "Stop looping {name}": "停止循环 {name}",
  "Loop {name}": "循环 {name}",
  "From {site}": "来自 {site}",
  "Played by the synth": "合成音",
  "Drum kit": "鼓组",
  Sounds: "音色",
  Rig: "音色台",
  "Open the rig": "打开音色台",
  Between: "中间",
  "Drag the microphone between the speaker's centre and its edge": "把话筒在喇叭中心和边缘之间拖动",
  "Drag a knob up or down. Double-click to put it back. Each change takes a few seconds to be heard.": "上下拖动旋钮调节，双击恢复。每次调整要几秒才能听到。",
  "Part {n}": "声部 {n}",
  "Pickup position": "拾音器",
  "At the neck": "琴颈",
  "In the middle": "中间",
  "At the bridge": "琴桥",
  Tone: "音色调节",
  "Adjust the tone": "调整音色",
  Attack: "拨弦",
  Fingers: "指弹",
  "Hard pick": "硬拨片",
  Amp: "音箱",
  Drive: "失真",
  Clean: "清音",
  Saturated: "饱和",
  Low: "低音",
  Mid: "中音",
  High: "高音",
  Cabinet: "箱体",
  Speakers: "喇叭",
  "4×10 bass": "4×10 贝斯箱",
  "4×12 closed": "4×12 封闭箱",
  "1×12 open": "1×12 开背箱",
  Microphone: "话筒",
  Centre: "中心",
  Edge: "边缘",
  Room: "房间",
  Dry: "干",
  Large: "大",
  "Back to the preset": "恢复预设",
  "Each change takes a few seconds to be heard.": "每次调整要几秒才能听到。",
  "Modelled (beta)": "建模（测试）",
  "Electric, clean": "电吉他 清音",
  "Electric, crunch": "电吉他 轻失真",
  "Electric, lead": "电吉他 Lead",
  "Bass, fingers": "贝斯 指弹",
  "Bass, pick": "贝斯 拨片",
  "Hide the song list": "收起歌曲列表",
  "Hide the song list (⌘\\)": "收起歌曲列表（⌘\\）",
  "Show the song list (⌘\\)": "展开歌曲列表（⌘\\）",
  Size: "大小",
  Downloads: "下载次数",
  Rating: "评分",
  "{n} votes": "{n} 票",
  "More by {artist}": "{artist} 的更多谱子",
  "Couldn't look up this tab's details. It can still be downloaded.": "查不到这份谱的详情，但仍然可以下载。",
  "Your tabs live here": "你的谱子都在这里",
  "Tabs you download from the library or add from Guitar Pro files on your computer are kept here, ready to play offline.": "从谱库下载的谱子，或从本机添加的 Guitar Pro 文件，都会保存在这里，离线也能播放。",
  "Browse popular tabs": "看看热门谱子",
  "No tabs match “{q}”.": "没有和“{q}”匹配的谱子。",
  "Unknown artist": "未知歌手",
  Length: "长度",
  Added: "添加于",
  "Show in folder": "在文件夹中显示",
  "Double-click to open": "双击打开",
  Later: "稍后",
  "Back to the start (Home)": "回到开头（Home）",
  "Back to the start": "回到开头",
  "Pick a tab to see its parts and open it.": "选一份谱子，查看声部并打开。",
  "Pick a tab to see where it's from and download it.": "选一份谱子，查看来源并下载。",
  Downloaded: "已下载",
  "More drum kits…": "更多鼓组…",
  "More sounds…": "更多音色…",
  "{name} is ready.": "{name} 已就绪。",
  "Could not download {name}: {msg}": "无法下载 {name}：{msg}",
  "Drum kits": "鼓组",
  "For the drum parts of tabs.": "用于曲谱里的鼓声部。",
  Guitars: "吉他",
  "Clean, acoustic, overdriven, distorted and more.": "清音、原声、过载、失真等。",
  Basses: "贝斯",
  "Finger, pick, fretless, slap and synth basses.": "指弹、拨片、无品、击勾弦和合成贝斯。",
  "Looking up the sound library…": "正在获取音色库…",
  "The sounds tabs play with. A few come with Prisjam; download others one at a time, only what you want.": "播放曲谱用的音色。Prisjam 自带几种，其余的可以按需单独下载。",
  "Downloaded: {size}.": "已下载 {size}。",
  "Couldn't reach the sound library, so only the sounds on this computer are shown. The download source is set under Models.": "连不上音色库，只显示本机已有的音色。下载来源可在“模型”里设置。",
  "Try again": "重试",
  "Hear {name}": "试听 {name}",
  "Hear it": "试听",
  "Download it to hear it": "下载后可试听",
  "Sounds from GeneralUser GS 2.0.3 by S. Christian Collins, free to use and share.": "音色来自 S. Christian Collins 的 GeneralUser GS 2.0.3，可免费使用和分享。",
  Sound: "音色",
  "Plucked strings (synth)": "拨弦合成音",
  "Built in": "内置",
  "Getting the sound ready…": "正在准备声音…",
  "Bar {n}": "第 {n} 小节",
  "Hear this part": "听这个声部",
  "Guitar Pro files": "Guitar Pro 文件",
  Artists: "歌手",
  "Songs called “{q}”": "歌名含“{q}”的谱",
  "Loading…": "正在加载…",
  "Nothing found. Try the song's name alone, or the artist's name.": "没找到。试试只输入歌名，或者歌手名。",
  "Downloading…": "正在下载…",
  "Download and open": "下载并打开",
  Open: "打开",
  Tabs: "谱库",
  "In your tabs.": "已在“我的谱子”里。",
  "Filter your tabs": "筛选我的谱子",
  "Tabs you download or add from your computer are kept here.": "下载的谱子和从电脑添加的谱子都会放在这里。",
  "Source:": "来源：",
  ", shared by its users for personal study.": "，由网站用户分享，仅供个人学习。",
  "Added from your computer.": "从电脑添加。",
  "Show in Finder": "在 Finder 中显示",
  "Use with a song": "用到歌曲",
  Song: "歌曲",
  "Choose a song…": "选择一首歌…",
  "Line it up": "对齐",
  "The tab is lined up with the recording and shown in the song's guitar and bass lanes. The song's guitar or bass notes are needed.": "谱子会和录音对齐，显示在这首歌的吉他和贝斯车道里。需要这首歌已有吉他或贝斯的音符。",
  "Search songs or artists on gprotab.net": "在 gprotab.net 搜索歌名或歌手",
  "Add from files…": "从文件添加…",
  Popular: "热门",
  New: "最新",
  "Search: {q}": "搜索：{q}",
  "My tabs ({n})": "我的谱子（{n}）",
  "The tab is in the song: {matched} of its {tracks} parts matched the stems.": "谱子已用到这首歌：{tracks} 个声部中有 {matched} 个对上了分轨。",
  "The tab is in the song; none of its parts clearly matched a stem.": "谱子已用到这首歌，但没有声部和分轨明显对上。",
  Score: "谱面",
  Tracks: "音轨",
  "Back to the stems (T)": "回到分轨（T）",
  "Show the tablature as a page (T)": "以整页显示谱子（T）",
  "Back to the stems": "回到分轨",
  "Print…": "打印…",
  "Print the page, or save it as a PDF": "打印谱面，或存成 PDF",
  "Track {n}": "第 {n} 轨",
  "capo {n}": "变调夹 {n} 品",
  "The tablature isn't ready yet. Show the notes of a guitar or bass stem, or find a tab online.": "谱子还没准备好。先在吉他或贝斯车道显示音符，或者在线查找一份谱。",
  "Tablature as a page, or back to the stems": "整页谱面，或回到分轨",
  "Find a tab": "查找谱子",
  "“{song}” by {artist} is now this song's tablature.": "已把 {artist} 的《{song}》设为这首歌的谱子。",
  "{matched} of its {tracks} parts were matched to the stems.": "谱里 {tracks} 个声部中有 {matched} 个对上了分轨。",
  "None of its parts clearly matched a stem; each lane shows the closest one.": "没有声部和分轨明显对上，每个车道先显示最接近的一个。",
  "It doesn't follow the recording closely: it may be another version of the song.": "这份谱和录音对得不太紧，可能是别的版本。",
  "Your old tablature is one undo away (⌘Z), or use Start over.": "之前的谱按 ⌘Z 就能找回，也可以点“重新生成”。",
  "Done": "完成",
  "Song name, or artist - song": "歌名，或“歌手 - 歌名”",
  "Searching…": "正在搜索…",
  "Search": "搜索",
  "Tabs found": "找到的谱子",
  "Nothing found. Try the song's name alone, spelled out.": "没找到。试试只输入英文歌名，标点去掉。",
  "Looking it up…": "正在查看…",
  "{n} downloads": "下载 {n} 次",
  "Open its page": "打开网页",
  "Split the song first, then show the notes of its guitar or bass: they're needed to line the tab up with the recording.": "请先把歌曲分轨，再显示吉他或贝斯的音符：要靠它们把谱子和录音对齐。",
  "Show the notes of a guitar or bass stem first (♪ on its lane): they're needed to line the tab up with the recording.": "请先显示吉他或贝斯分轨的音符（车道上的 ♪）：要靠它们把谱子和录音对齐。",
  "Find a tab for this song on gprotab.net": "在 gprotab.net 上找这首歌的谱",
  "This one isn't a Guitar Pro file, so it can't be read. Pick another.": "这份不是 Guitar Pro 文件，读不了，请换一份。",
  "Tabs are shared by the users of": "谱子由",
  "for personal study. The source stays with the tab.": "的用户分享，仅供个人学习。导入后会一直标明来源。",
  "Lining it up…": "正在对齐…",
  "Use this tab": "使用这份谱",
  "Open the tab's page on {site}": "在 {site} 打开这份谱的网页",
  "Tab from {site}: {artist} – {title}": "谱子来自 {site}：{artist} – {title}",
  "Editing tablature (click a note first)": "编辑六线谱（先点一个音符）",
  "Fret (two digits quickly for 10 and up)": "品位（10 以上快速连按两位）",
  "Previous or next note (with Shift, a sixteenth)": "上一个或下一个音符（按住 Shift 移动一个十六分音符）",
  "String above or below (with Alt, move the note there)": "上一根或下一根弦（按住 Alt 把音符移过去）",
  "Longer or shorter note value": "时值加长或缩短",
  "Dotted, triplet": "附点、三连音",
  "Hammer-on, palm mute, dead note, bend, vibrato, slide": "击弦/勾弦、闷音、死音、推弦、揉弦、滑音",
  "Remove the note": "删除音符",
  "Undo (with Shift, redo)": "撤销（按住 Shift 重做）",
  "Show the tablature of {label}": "显示{label}的六线谱",
  "Writes out the notes of the guitar, bass and piano stems: shown as a piano roll or tablature, saved as MIDI or Guitar Pro.":
    "扒出吉他、贝斯和钢琴分轨的音符：以钢琴卷帘或六线谱显示，可存成 MIDI 或 Guitar Pro。",
};
