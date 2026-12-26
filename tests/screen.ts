// What a terminal shows after some output: each line's text, and with it the
// colours and styles it is in.

type Pen = Record<string, string>;
const OFF: Record<number, string[]> = { 22: ["1", "2"], 23: ["3"], 24: ["4"], 27: ["7"], 28: ["8"], 29: ["9"], 39: ["fg"], 49: ["bg"] };
const wide = (c: string) => /\p{Emoji_Presentation}|[\u1100-\u115f\u2e80-\u303e\u3041-\ua4cf\uac00-\ud7a3\uf900-\ufaff\ufe30-\ufe6f\uff00-\uff60\uffe0-\uffe6]/u.test(c);

export class Screen {
  private readonly lines: { c: string; pen: string }[][] = [[]];
  private x = 0; private y = 0;
  private pen: Pen = {};
  cursor = true;
  private cols: number; private rows: number;
  constructor(cols: number, rows: number) { this.cols = cols; this.rows = rows; }
  /** The first line in the window. What has scrolled away stays away. */
  private top = 0;
  private down() { this.y++; while (this.lines.length <= this.y) this.lines.push([]); this.top = Math.max(this.top, this.y - this.rows + 1); }
  private sgr(codes: number[]) {
    for (let i = 0; i < codes.length; i++) {
      const c = codes[i];
      if (!c) this.pen = {};
      else if (OFF[c]) for (const k of OFF[c]) delete this.pen[k];
      else if (c === 38 || c === 48) { const n = codes[i + 1] === 5 ? 3 : 5; this.pen[c === 38 ? "fg" : "bg"] = codes.slice(i, i + n).join(";"); i += n - 1; }
      else if (c < 10) this.pen[c] = "on";
      else this.pen[(c >= 40 && c < 50) || c >= 100 ? "bg" : "fg"] = String(c);
    }
  }
  resize(cols: number, rows: number) { this.cols = cols; this.rows = rows; this.top = Math.max(this.top, this.y - rows + 1); }
  write(text: string) {
    for (const [t, csi, args = "", final] of text.matchAll(/\x1b(\[)([0-9;?]*)([A-Za-z])|\x1b.|[\s\S]/gu)) {
      const n = Number(args) || 1, line = this.lines[this.y];
      if (csi) switch (final) {
        case "A": this.y = Math.max(this.top, this.y - n); break;
        case "B": this.y = Math.min(this.lines.length - 1, this.y + n); break;
        case "C": this.x = Math.min(this.cols - 1, this.x + n); break;
        case "D": this.x = Math.max(0, Math.min(this.x, this.cols - 1) - n); break;
        case "G": this.x = n - 1; break;
        case "H": { const [r, c] = args.split(";").map(Number); this.y = this.top + (r || 1) - 1; this.x = (c || 1) - 1; while (this.lines.length <= this.y) this.lines.push([]); break; }
        case "J": if (args === "2") { this.lines.length = this.top + 1; this.lines[this.top] = []; } else { line.length = Math.min(line.length, this.x); this.lines.length = this.y + 1; } break;
        case "K": if (args === "2") line.length = 0; else line.length = Math.min(line.length, this.x); break;
        case "m": this.sgr(args.split(";").map(Number)); break;
        case "c": case "n": case "t": break; // a Windows terminal asking about the one it is in
        case "h": case "l": if (args === "?25") this.cursor = final === "h"; break;
        default: throw new Error(`the screen doesn't know ${JSON.stringify(t)}`);
      }
      else if (t === "\n") this.down();
      else if (t === "\r") this.x = 0;
      else if (t === "\b") this.x = Math.max(0, this.x - 1);
      else if (t >= " " && t !== "\x7f") {
        const w = wide(t) ? 2 : 1;
        if (this.x + w > this.cols) { this.x = 0; this.down(); }
        const l = this.lines[this.y], pen = Object.entries(this.pen).sort().map(([k, v]) => `${k}=${v}`).join(",");
        while (l.length < this.x) l.push({ c: " ", pen: "" });
        l[this.x] = { c: t, pen };
        if (w === 2) l[this.x + 1] = { c: "", pen };
        this.x += w;
      }
    }
    return this;
  }
  /** Every line, styles written as `‹…›` where they change. */
  show(styles = true) {
    return this.lines.map((l) => {
      let was = "", out = "";
      for (const { c, pen } of l) { const p = c === " " && !/bg|7=|4=|9=/.test(pen) ? was : pen; if (styles && p !== was) out += `‹${p}›`; was = p; out += c; }
      return out.trimEnd();
    }).join("\n").trimEnd() + (this.cursor ? "" : "\n(no cursor)");
  }
}
