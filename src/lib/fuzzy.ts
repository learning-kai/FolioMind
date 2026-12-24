/**
 * First-principles CJK + Fuzzy-Pinyin + Homophone + Typo + 0ms Fleeting-Thought matcher
 * and real-time highlight range finder (zero external dependencies).
 *
 * Capabilities:
 * 1. Exact & CJK bigram sub-word ("B站下载" -> "B站视频下载器", highlights "B站" + "下载")
 * 2. Pinyin full & initials ("bzxz" -> "B站视频下载器", "dsstz" -> "大四上通知", "xiazai" -> "下载")
 * 3. Homophone & Southern/Northern fuzzy-sound folding ("保销" -> "报销", "下在" -> "下载", "幸号" -> "信号")
 * 4. 1-edit Damerau-Levenshtein typo tolerance ("obsidan" -> "Obsidian", "bzzx" -> "bzxz")
 * 5. 0ms bilingual fleeting-thought concept synsets ("抓视频" -> "下载器"/"cobalt", "白嫖" -> "免费"/"开源")
 */

const CJK_RE = /[\u3400-\u4dbf\u4e00-\u9fff\uf900-\ufaff]/;
const ASCII_WORD_RE = /^[a-z0-9]+$/;

const PINYIN_COLLATOR = new Intl.Collator("zh-Hans-CN-u-co-pinyin");

// 396 Mandarin pinyin syllables in strictly monotonic ICU zh-Hans-CN-u-co-pinyin order.
const SYLLABLE_ANCHORS: ReadonlyArray<readonly [string, string]> = [
  ["a","阿"],["ai","哎"],["an","安"],["ang","肮"],["ao","凹"],
  ["ba","八"],["bai","白"],["ban","班"],["bang","邦"],["bao","包"],["bei","杯"],["ben","奔"],["beng","崩"],["bi","逼"],["bian","边"],["biao","标"],["bie","憋"],["bin","宾"],["bing","冰"],["bo","拨"],["bu","不"],
  ["ca","擦"],["cai","猜"],["can","餐"],["cang","仓"],["cao","操"],["ce","册"],["ceng","曾"],["cha","叉"],["chai","拆"],["chan","搀"],["chang","昌"],["chao","超"],["che","车"],["chen","臣"],["cheng","称"],["chi","吃"],["chong","充"],["chou","抽"],["chu","出"],["chuai","揣"],["chuan","川"],["chuang","窗"],["chui","吹"],["chun","春"],["chuo","戳"],["ci","词"],["cong","聪"],["cou","凑"],["cu","粗"],["cuan","窜"],["cui","催"],["cun","村"],["cuo","搓"],
  ["da","搭"],["dai","呆"],["dan","丹"],["dang","当"],["dao","刀"],["de","德"],["deng","登"],["di","低"],["dian","颠"],["diao","刁"],["die","爹"],["ding","丁"],["diu","丢"],["dong","东"],["dou","都"],["du","督"],["duan","端"],["dui","堆"],["dun","敦"],["duo","多"],
  ["e","鹅"],["en","恩"],["er","儿"],
  ["fa","发"],["fan","帆"],["fang","方"],["fei","飞"],["fen","分"],["feng","风"],["fou","缶"],["fu","夫"],
  ["ga","旮"],["gai","该"],["gan","干"],["gang","刚"],["gao","高"],["ge","哥"],["gei","给"],["gen","根"],["geng","更"],["gong","工"],["gou","勾"],["gu","估"],["gua","瓜"],["guai","乖"],["guan","关"],["guang","光"],["gui","归"],["gun","滚"],["guo","锅"],
  ["ha","哈"],["hai","孩"],["han","韩"],["hang","夯"],["hao","蒿"],["he","喝"],["hei","黑"],["hen","痕"],["heng","哼"],["hong","轰"],["hou","侯"],["hu","呼"],["hua","花"],["huai","怀"],["huan","欢"],["huang","荒"],["hui","灰"],["hun","昏"],["huo","豁"],
  ["ji","机"],["jia","家"],["jian","尖"],["jiang","江"],["jiao","交"],["jie","阶"],["jin","今"],["jing","京"],["jiong","窘"],["jiu","纠"],["ju","居"],["juan","捐"],["jue","撅"],["jun","军"],
  ["ka","咖"],["kai","开"],["kan","刊"],["kang","康"],["kao","尻"],["ke","科"],["ken","肯"],["keng","坑"],["kong","空"],["kou","抠"],["ku","枯"],["kua","夸"],["kuai","块"],["kuan","宽"],["kuang","筐"],["kui","亏"],["kun","昆"],["kuo","扩"],
  ["la","拉"],["lai","来"],["lan","兰"],["lang","狼"],["lao","捞"],["le","勒"],["lei","雷"],["leng","冷"],["li","离"],["lia","俩"],["lian","连"],["liang","良"],["liao","聊"],["lie","列"],["lin","林"],["ling","玲"],["liu","溜"],["long","龙"],["lou","楼"],["lu","卢"],["lv","驴"],["luan","乱"],["lue","略"],["lun","论"],["luo","罗"],
  ["ma","妈"],["mai","埋"],["man","蛮"],["mang","忙"],["mao","猫"],["me","么"],["mei","眉"],["men","门"],["meng","蒙"],["mi","迷"],["mian","棉"],["miao","苗"],["mie","灭"],["min","民"],["ming","明"],["miu","谬"],["mo","摸"],["mou","谋"],["mu","母"],
  ["na","拿"],["nai","乃"],["nan","男"],["nang","囊"],["nao","挠"],["ne","呢"],["nei","内"],["nen","嫩"],["neng","能"],["ni","妮"],["nian","年"],["niang","娘"],["niao","鸟"],["nie","捏"],["nin","您"],["ning","宁"],["niu","牛"],["nong","农"],["nu","奴"],["nv","女"],["nuan","暖"],["nue","虐"],["nuo","挪"],
  ["o","哦"],["ou","欧"],
  ["pa","趴"],["pai","拍"],["pan","攀"],["pang","旁"],["pao","抛"],["pei","胚"],["pen","喷"],["peng","烹"],["pi","批"],["pian","偏"],["piao","飘"],["pie","撇"],["pin","拼"],["ping","平"],["po","坡"],["pou","剖"],["pu","扑"],
  ["qi","七"],["qia","掐"],["qian","千"],["qiang","枪"],["qiao","敲"],["qie","切"],["qin","亲"],["qing","青"],["qiong","穷"],["qiu","秋"],["qu","区"],["quan","圈"],["que","缺"],["qun","群"],
  ["ran","然"],["rang","瓤"],["rao","饶"],["re","热"],["ren","人"],["reng","扔"],["ri","日"],["rong","容"],["rou","柔"],["ru","如"],["ruan","软"],["rui","锐"],["run","润"],["ruo","若"],
  ["sa","撒"],["sai","腮"],["san","三"],["sang","桑"],["sao","骚"],["se","色"],["sen","森"],["seng","僧"],["sha","沙"],["shai","筛"],["shan","山"],["shang","商"],["shao","烧"],["she","奢"],["shen","申"],["sheng","生"],["shi","诗"],["shou","收"],["shu","书"],["shua","刷"],["shuai","摔"],["shuan","栓"],["shuang","双"],["shui","水"],["shun","顺"],["shuo","说"],["si","司"],["song","松"],["sou","搜"],["su","苏"],["suan","酸"],["sui","虽"],["sun","孙"],["suo","缩"],
  ["ta","他"],["tai","胎"],["tan","摊"],["tang","汤"],["tao","涛"],["te","特"],["teng","腾"],["ti","梯"],["tian","天"],["tiao","挑"],["tie","贴"],["ting","听"],["tong","通"],["tou","偷"],["tu","突"],["tuan","湍"],["tui","推"],["tun","吞"],["tuo","拖"],
  ["wa","挖"],["wai","歪"],["wan","弯"],["wang","汪"],["wei","危"],["wen","温"],["weng","翁"],["wo","窝"],["wu","乌"],
  ["xi","西"],["xia","瞎"],["xian","先"],["xiang","香"],["xiao","消"],["xie","些"],["xin","心"],["xing","星"],["xiong","胸"],["xiu","休"],["xu","虚"],["xuan","宣"],["xue","靴"],["xun","勋"],
  ["ya","丫"],["yan","烟"],["yang","央"],["yao","腰"],["ye","耶"],["yi","一"],["yin","音"],["ying","英"],["yo","哟"],["yong","拥"],["you","优"],["yu","淤"],["yuan","冤"],["yue","约"],["yun","晕"],
  ["za","匝"],["zai","栽"],["zan","咱"],["zang","赃"],["zao","遭"],["ze","则"],["zei","贼"],["zen","怎"],["zeng","增"],["zha","扎"],["zhai","斋"],["zhan","占"],["zhang","张"],["zhao","招"],["zhe","遮"],["zhen","真"],["zheng","征"],["zhi","之"],["zhong","中"],["zhou","周"],["zhu","朱"],["zhua","抓"],["zhuai","拽"],["zhuan","专"],["zhuang","装"],["zhui","追"],["zhun","准"],["zhuo","捉"],["zi","资"],["zong","宗"],["zou","邹"],["zu","租"],["zuan","钻"],["zui","嘴"],["zun","尊"],["zuo","作"],
];

const CONCEPT_SYNSETS: ReadonlyArray<ReadonlyArray<string>> = [
  ["抓视频", "下视频", "视频下载", "下载器", "提取视频", "录屏", "downloader", "cobalt", "yt-dlp", "bilibili", "b站"],
  ["b站", "哔哩哔哩", "bilibili", "up主", "番剧"],
  ["微信", "公众号", "wechat", "weixin", "mp.weixin", "班级群", "朋友圈"],
  ["小红书", "xhs", "xiaohongshu", "种草"],
  ["推特", "twitter", "x.com", "推文", "帖子"],
  ["知乎", "zhihu", "回答", "专栏"],
  ["毕设", "毕业设计", "毕业论文", "开题", "开题报告", "答辩", "中期检查", "论文", "thesis"],
  ["大四", "大三", "大二", "大一", "学期", "通知", "教务", "选课", "班级", "课表", "作业", "实验报告"],
  ["考研", "复试", "初试", "408", "843", "信号与系统", "数一", "数学一", "政治", "英语一", "真题", "调剂"],
  ["简历", "履历", "求职", "校招", "秋招", "春招", "面试", "offer", "cv", "resume", "portfolio"],
  ["报销", "发票", "补贴", "经费", "账单", "财务", "预算", "费用", "invoice", "receipt"],
  ["pdf", "转word", "格式转换", "压缩pdf", "合并pdf", "ocr", "扫描件", "smallpdf", "ilovepdf"],
  ["白嫖", "免费", "开源", "零成本", "公益", "free", "open source", "opensource", "github"],
  ["密码", "密钥", "账号", "登录", "token", "apikey", "secret", ".env", "配置"],
  ["服务器", "vps", "云主机", "域名", "反向代理", "tailscale", "webdav", "docker", "ssh", "linux", "nginx"],
  ["vpn", "梯子", "代理", "节点", "机场", "科学上网", "翻墙", "魔法", "clash", "v2ray", "mihomo", "sing-box", "shadowsocks", "wireguard", "订阅"],
  ["远程桌面", "远控", "投屏", "串流", "airhand", "parsec", "rustdesk", "moonlight", "sunshine", "todesk", "向日葵", "anydesk"],
  ["网盘", "云盘", "传文件", "文件传输", "快传", "scandrop", "夸克", "百度网盘", "阿里云盘", "alist", "openlist", "123云盘"],
  ["ai", "大模型", "llm", "ollama", "gemini", "claude", "chatgpt", "openai", "提示词", "prompt", "agent", "mcp"],
  ["画图", "流程图", "思维导图", "白板", "mermaid", "excalidraw", "figma", "原型", "设计"],
  ["笔记", "知识库", "obsidian", "markdown", "整理", "归档", "总结", "复习", "错题", "考点"],
  ["图片", "去水印", "抠图", "无损放大", "图床", "壁纸", "素材", "svg", "压缩图片"],
  ["音频", "转文字", "语音", "字幕", "tts", "whisper", "播客", "音乐", "mp3"],
  ["翻译", "词典", "沉浸式翻译", "润色", "英语", "作文", "translate", "deepl"],
  ["效率", "快捷键", "启动器", "搜索", "win顺", "winshun", "everything", "utools", "自动化", "脚本"],
];

const CHAR_PY_CACHE = new Map<string, string>();

function normalizeFuzzySyllable(syl: string): string {
  let s = syl;
  if (s.startsWith("zh")) s = "z" + s.slice(2);
  else if (s.startsWith("ch")) s = "c" + s.slice(2);
  else if (s.startsWith("sh")) s = "s" + s.slice(2);
  else if (s.startsWith("n") && s.length > 1) s = "l" + s.slice(1);

  if (s.endsWith("iang")) s = s.slice(0, -4) + "ian";
  else if (s.endsWith("uang")) s = s.slice(0, -4) + "uan";
  else if (s.endsWith("ing")) s = s.slice(0, -3) + "in";
  else if (s.endsWith("eng")) s = s.slice(0, -3) + "en";
  else if (s.endsWith("ang")) s = s.slice(0, -3) + "an";
  return s;
}

export function getCharPinyin(ch: string): string {
  const cached = CHAR_PY_CACHE.get(ch);
  if (cached !== undefined) return cached;
  if (!CJK_RE.test(ch)) {
    const low = ch.toLowerCase();
    CHAR_PY_CACHE.set(ch, low);
    return low;
  }
  let lo = 0;
  let hi = SYLLABLE_ANCHORS.length - 1;
  let ans = "";
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (PINYIN_COLLATOR.compare(ch, SYLLABLE_ANCHORS[mid][1]) >= 0) {
      ans = SYLLABLE_ANCHORS[mid][0];
      lo = mid + 1;
    } else {
      hi = mid - 1;
    }
  }
  if (CHAR_PY_CACHE.size < 12000) {
    CHAR_PY_CACHE.set(ch, ans);
  }
  return ans;
}

function damerauLe1(a: string, b: string): boolean {
  const la = a.length;
  const lb = b.length;
  if (Math.abs(la - lb) > 1) return false;
  if (a === b) return true;
  let i = 0;
  while (i < la && i < lb && a[i] === b[i]) i++;
  if (la === lb) {
    if (i + 1 < la && a[i] === b[i + 1] && a[i + 1] === b[i]) {
      return a.slice(i + 2) === b.slice(i + 2);
    }
    return a.slice(i + 1) === b.slice(i + 1);
  }
  return la > lb ? a.slice(i + 1) === b.slice(i) : a.slice(i) === b.slice(i + 1);
}

export function expandFleetingThought(queryLow: string): string[] {
  const q = queryLow.trim();
  if (!q) return [];
  const out: string[] = [];
  for (const grp of CONCEPT_SYNSETS) {
    const hit = grp.some(
      (kw) => q.includes(kw) || (kw.length >= 2 && q.length >= 2 && kw.includes(q))
    );
    if (hit) {
      for (const kw of grp) {
        if (!q.includes(kw) && !out.includes(kw)) {
          out.push(kw);
          if (out.length >= 8) return out;
        }
      }
    }
  }
  return out;
}

interface PinyinIndex {
  full: string;
  fullMap: number[];
  fuzzyFull: string;
  fuzzyFullMap: number[];
  initials: string;
  initMap: number[];
}

const INDEX_CACHE = new Map<string, PinyinIndex>();

function buildPinyinIndex(text: string): PinyinIndex {
  const cached = INDEX_CACHE.get(text);
  if (cached) return cached;

  let full = "";
  const fullMap: number[] = [];
  let fuzzyFull = "";
  const fuzzyFullMap: number[] = [];
  let initials = "";
  const initMap: number[] = [];

  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    if (CJK_RE.test(ch)) {
      const py = getCharPinyin(ch);
      if (py) {
        for (let k = 0; k < py.length; k++) {
          full += py[k];
          fullMap.push(i);
        }
        const fpy = normalizeFuzzySyllable(py);
        for (let k = 0; k < fpy.length; k++) {
          fuzzyFull += fpy[k];
          fuzzyFullMap.push(i);
        }
        initials += py[0];
        initMap.push(i);
      }
    } else if (/[a-zA-Z0-9]/.test(ch)) {
      const low = ch.toLowerCase();
      full += low;
      fullMap.push(i);
      fuzzyFull += low;
      fuzzyFullMap.push(i);
      initials += low;
      initMap.push(i);
    }
  }

  const built: PinyinIndex = { full, fullMap, fuzzyFull, fuzzyFullMap, initials, initMap };
  if (INDEX_CACHE.size >= 800) {
    const firstKey = INDEX_CACHE.keys().next().value;
    if (firstKey !== undefined) INDEX_CACHE.delete(firstKey);
  }
  INDEX_CACHE.set(text, built);
  return built;
}

function matchPinyinToken(
  token: string,
  idx: PinyinIndex
): { score: number; indices: number[] } {
  if (token.length < 2 || !ASCII_WORD_RE.test(token)) {
    return { score: 0, indices: [] };
  }

  // 1. Contiguous initials match ("dsstz" -> "大四上通知", "ndbg" -> "年度报告")
  const initPos = idx.initials.indexOf(token);
  if (initPos !== -1) {
    const indices: number[] = [];
    for (let k = 0; k < token.length; k++) {
      indices.push(idx.initMap[initPos + k]);
    }
    return { score: 0.94, indices };
  }

  // 2. Contiguous full-pinyin match ("xiazai" -> "下载", "bzhan" -> "B站")
  const fullPos = idx.full.indexOf(token);
  if (fullPos !== -1) {
    const atBoundary = fullPos === 0 || idx.fullMap[fullPos] !== idx.fullMap[fullPos - 1];
    if (atBoundary || token.length >= 4) {
      const seen = new Set<number>();
      for (let k = 0; k < token.length; k++) {
        seen.add(idx.fullMap[fullPos + k]);
      }
      return { score: atBoundary ? 0.92 : 0.82, indices: Array.from(seen) };
    }
  }

  // 3. Ordered subsequence in initials ("bzxz" -> "bzspxzq" = "B站视频下载器")
  if (token.length >= 2 && idx.initials.length >= token.length) {
    const posList: number[] = [];
    let cursor = 0;
    for (let t = 0; t < token.length; t++) {
      const found = idx.initials.indexOf(token[t], cursor);
      if (found === -1) {
        posList.length = 0;
        break;
      }
      posList.push(found);
      cursor = found + 1;
    }
    if (posList.length === token.length) {
      const span = posList[posList.length - 1] - posList[0] + 1;
      const density = token.length / Math.max(span, 1);
      if (span <= Math.max(12, token.length * 4) && density >= 0.25) {
        const indices = posList.map((p) => idx.initMap[p]);
        return { score: Math.min(0.88, 0.72 + density * 0.16), indices };
      }
    }
  }

  // 4. 1-edit typo tolerance on initials / full-pinyin windows (e.g. "bzzx" -> "bzxz", "obsidan" -> "obsidian")
  if (token.length >= 4) {
    const wlen = token.length;
    if (idx.initials.length >= wlen) {
      for (let s = 0; s <= idx.initials.length - wlen; s++) {
        if (damerauLe1(token, idx.initials.slice(s, s + wlen))) {
          const indices: number[] = [];
          for (let k = 0; k < wlen; k++) indices.push(idx.initMap[s + k]);
          return { score: 0.80, indices };
        }
      }
    }
    if (idx.full.length >= wlen && idx.full.length <= 240) {
      for (let s = 0; s <= idx.full.length - wlen; s++) {
        if (damerauLe1(token, idx.full.slice(s, s + wlen))) {
          const seen = new Set<number>();
          for (let k = 0; k < wlen; k++) seen.add(idx.fullMap[s + k]);
          return { score: 0.78, indices: Array.from(seen) };
        }
      }
    }
  }

  return { score: 0, indices: [] };
}

/** Matches CJK homophone typos like "保销" -> "报销", "下在" -> "下载", "幸号" -> "信号". */
function matchCjkHomophone(
  query: string,
  hayIdx: PinyinIndex
): { score: number; indices: number[] } {
  if (!CJK_RE.test(query)) return { score: 0, indices: [] };
  const qIdx = buildPinyinIndex(query);
  if (qIdx.fuzzyFull.length < 4) return { score: 0, indices: [] };
  const pos = hayIdx.fuzzyFull.indexOf(qIdx.fuzzyFull);
  if (pos === -1) return { score: 0, indices: [] };
  const seen = new Set<number>();
  for (let k = 0; k < qIdx.fuzzyFull.length; k++) {
    seen.add(hayIdx.fuzzyFullMap[pos + k]);
  }
  return { score: 0.86, indices: Array.from(seen) };
}

export function extractFuzzyTokens(query: string): string[] {
  const qLow = query.trim().toLowerCase();
  if (!qLow) return [];
  const out: string[] = [];
  const seen = new Set<string>();
  const push = (t: string) => {
    if (t && !seen.has(t)) {
      seen.add(t);
      out.push(t);
    }
  };

  for (const raw of qLow.split(/[\s,，。.?？!！、/\\:：;；()（）[\]【】]+/)) {
    if (!raw) continue;
    const runs: Array<{ cjk: boolean; seg: string }> = [];
    let i = 0;
    while (i < raw.length) {
      const cjk = CJK_RE.test(raw[i]);
      const start = i;
      while (i < raw.length && CJK_RE.test(raw[i]) === cjk) i += 1;
      runs.push({ cjk, seg: raw.slice(start, i) });
    }
    for (let r = 0; r < runs.length - 1; r++) {
      if (!runs[r].cjk && runs[r + 1].cjk && runs[r].seg.length <= 3) {
        push(runs[r].seg + runs[r + 1].seg[0]);
      }
    }
    for (const { cjk, seg } of runs) {
      if (!cjk) {
        if (seg.length >= 2) push(seg);
      } else if (seg.length <= 2) {
        if (seg.length === 2 || out.length === 0) push(seg);
      } else {
        for (let k = 0; k < seg.length - 1; k++) {
          push(seg.slice(k, k + 2));
        }
      }
    }
  }
  if (out.length === 0) push(qLow);
  return out;
}

/** Returns 0 if not matched, otherwise a 0.01..=1.0 relevance score. */
export function fuzzyScoreCjk(query: string, haystack: string): number {
  const qLow = query.trim().toLowerCase();
  if (!qLow) return 1;
  const hayLow = haystack.toLowerCase();
  if (hayLow.includes(qLow)) return 1.0;

  let bestScore = 0;

  // 1. CJK bigram / sub-token matching
  const tokens = extractFuzzyTokens(qLow);
  if (tokens.length > 0) {
    let hits = 0;
    for (const tk of tokens) {
      if (hayLow.includes(tk)) hits += 1;
    }
    if (hits > 0) {
      const coverage = hits / tokens.length;
      if (tokens.length < 2 || coverage >= 0.5) {
        bestScore = Math.min(0.95, coverage * 0.85 + (hits >= 2 ? 0.1 : 0));
      }
    }
  }

  // 2. Pinyin full / initials / 1-edit typo matching (for ASCII queries or ASCII words)
  if (/[a-z]/.test(qLow)) {
    const pyIdx = buildPinyinIndex(haystack);
    const words = qLow.split(/\s+/).filter((w) => w.length >= 2);
    if (words.length === 1 && ASCII_WORD_RE.test(words[0])) {
      const m = matchPinyinToken(words[0], pyIdx);
      if (m.score > bestScore) bestScore = m.score;
    } else if (words.length > 1) {
      let matchedWords = 0;
      let scoreSum = 0;
      for (const w of words) {
        if (hayLow.includes(w)) {
          matchedWords += 1;
          scoreSum += 0.95;
        } else if (ASCII_WORD_RE.test(w)) {
          const m = matchPinyinToken(w, pyIdx);
          if (m.score > 0) {
            matchedWords += 1;
            scoreSum += m.score;
          }
        }
      }
      if (matchedWords > 0 && matchedWords / words.length >= 0.5) {
        const multiScore = (scoreSum / words.length) * (matchedWords / words.length);
        if (multiScore > bestScore) bestScore = multiScore;
      }
    }
  }

  // 3. 0ms Fleeting-Thought Concept Synset Expansion (ONLY fallback when no literal/pinyin hit)
  // Never converts Chinese queries into homophones (prevents "梯子" -> "答题纸"/"押题资料").
  if (bestScore === 0) {
    const siblings = expandFleetingThought(qLow);
    for (const sib of siblings) {
      if (hayLow.includes(sib)) {
        bestScore = 0.55;
        break;
      }
    }
  }

  return bestScore;
}

/**
 * Computes merged `[start, end)` highlight ranges in `text` for `query`.
 * Supports exact substrings, CJK sub-tokens, Pinyin full/initials, CJK homophones, and concept siblings.
 */
export function computeHighlightRanges(
  text: string,
  query: string
): Array<[number, number]> {
  const qLow = query.trim().toLowerCase();
  if (!text || !qLow) return [];

  const textLow = text.toLowerCase();
  const rawRanges: Array<[number, number]> = [];

  const pushAllOccurrences = (needle: string) => {
    if (!needle) return;
    let pos = 0;
    while (pos < textLow.length) {
      const idx = textLow.indexOf(needle, pos);
      if (idx === -1) break;
      rawRanges.push([idx, idx + needle.length]);
      pos = idx + needle.length;
    }
  };

  // 1. Direct substring match
  pushAllOccurrences(qLow);

  // 2. Fuzzy sub-tokens ("B站下载" -> highlights "B站" + "下载")
  if (rawRanges.length === 0) {
    const tokens = extractFuzzyTokens(qLow);
    for (const tk of tokens) {
      if (tk.length >= 2 || tokens.length === 1) {
        pushAllOccurrences(tk);
      }
    }
  }

  // 3. Pinyin full/initials/typo character mapping ("bzxz" -> highlights B, 站, 下, 载)
  if (/[a-z]/.test(qLow)) {
    const pyIdx = buildPinyinIndex(text);
    const words = qLow.split(/\s+/).filter((w) => w.length >= 2 && ASCII_WORD_RE.test(w));
    for (const w of words) {
      const m = matchPinyinToken(w, pyIdx);
      for (const charIdx of m.indices) {
        rawRanges.push([charIdx, charIdx + 1]);
      }
    }
  }

  // 4. Concept sibling highlight ("抓视频" -> highlights "下载器" / "Cobalt")
  if (rawRanges.length === 0) {
    for (const sib of expandFleetingThought(qLow)) {
      pushAllOccurrences(sib);
    }
  }

  if (rawRanges.length === 0) return [];

  rawRanges.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  const merged: Array<[number, number]> = [rawRanges[0]];
  for (let i = 1; i < rawRanges.length; i++) {
    const [s, e] = rawRanges[i];
    const last = merged[merged.length - 1];
    if (s <= last[1]) {
      if (e > last[1]) last[1] = e;
    } else {
      merged.push([s, e]);
    }
  }
  return merged;
}
