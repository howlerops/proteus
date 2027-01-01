/** Tailwind can be told to put the app's own root in front of every rule. */
const ROOT = /^(?:(?:html|body|:root|#[^\s.:[>+~,]+)(?:\s+|$))+/

/**
 * The classes a stylesheet has a rule for. A rule that also needs another class, or a parent with one,
 * or that is only for print, doesn't count: putting the class on an element could then do nothing.
 */
export function classesIn(css: string): Set<string> {
  // Comments and strings can hold anything, and so can an escaped name, such as `md\:p-4` or `\31 0px`.
  const plain = css.replace(/\/\*[\s\S]*?\*\/|"(?:[^"\\]|\\[\s\S])*"|'(?:[^'\\]|\\[\s\S])*'|url\([^)"']*\)|\\([0-9a-f]{1,6})\s?|\\([\s\S])/gi, (_, hex?: string, char?: string) => {
    const code = hex ? parseInt(hex, 16) : char?.codePointAt(0)
    return code === undefined ? ' ' : away(String.fromCodePoint(code > 0x10ffff ? 0xfffd : code))
  })
  const found = new Set<string>()
  const inside: boolean[] = []
  for (const [, text, end] of plain.matchAll(/([^{};]*)([{};])/g)) {
    if (end === '}') inside.pop()
    if (end !== '{') continue
    const rule = text!.trim()
    const at = rule.startsWith('@')
    if (!at && inside.every(Boolean)) {
      let list = rule.replace(/(^|,)\s*:(?:where|is)\(/g, '$1')
      for (let was = ''; was !== list; ) [was, list] = [list, list.replace(/\([^()]*\)/g, '')]
      for (const one of list.split(',')) {
        const name = /^(?:&\s+)?\.([^\s.:#[>+~*)]+)(?=[\s:>+~)]|$)/.exec(one.trim().replace(ROOT, ''))?.[1]
        if (name) found.add(back(name))
      }
    }
    inside.push(at ? !/^@media\s+(?:only\s+)?print\b/.test(rule) : !rule.replace(ROOT, '').trim())
  }
  return found
}

/** Moves a character that means something in CSS out of the way, to a part of Unicode nobody uses. */
const AWAY = 0xf0000
const away = (c: string) => (/[\w-]/.test(c) || c.codePointAt(0)! > 0x7f ? c : String.fromCodePoint(AWAY + c.charCodeAt(0)))
const back = (name: string) => name.replace(/[\u{f0000}-\u{f007f}]/gu, (c) => String.fromCodePoint(c.codePointAt(0)! - AWAY))
