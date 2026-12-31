// Characters that draw nothing or change the order text is drawn in: what is read would not be what runs.
const HIDDEN = /(?![\t\n])[\p{Cc}\p{Cf}\p{Default_Ignorable_Code_Point}\u2028\u2029\u2800]/gu;

/** Text from an assistant with anything that could disguise it written out. Tabs and new lines stay. */
export function visible(text: string): string {
  return text.replace(HIDDEN, (c) => `\\u{${c.codePointAt(0)!.toString(16)}}`);
}

/** `visible`, with long runs of blank space counted instead of drawn, so they cannot push text out of sight. */
export function shortened(text: string): string {
  return visible(text)
    .replace(/\n(?:[^\S\n]*\n){3,}/g, (run) => `\n[${run.split("\n").length - 2} blank lines]\n`)
    .replace(/[^\S\n]{40,}/g, (run) => ` [${run.length} spaces] `);
}
