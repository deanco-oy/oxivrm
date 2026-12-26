// Leaves out the parts of a JavaScript file that belong to features which are not built in.

/**
 * Removes what stands between `// #if feature` and `// #endif`, or `// #else`, if `included` lacks
 * the feature. `everything` has all features there are.
 */
export function choose(text, included, everything) {
  /** For each `#if` around a line, whether to keep it. */
  const keep = [];
  let marks = 0;
  // Git may write files with \r\n on Windows.
  const lines = text.split(/\r?\n/).filter((line) => {
    const [, word, feature] = /^\s*\/\/ #(\w+) ?(\w*)\s*$/.exec(line) ?? [];
    if (!word) return !keep.includes(false);
    marks++;
    if (word === "if") {
      if (!everything.includes(feature)) throw new Error(`there is no feature ${feature}`);
      keep.push(included.includes(feature));
    } else if (keep.length === 0) {
      throw new Error(`#${word} comes without #if`);
    } else if (word === "else") {
      keep.push(!keep.pop());
    } else if (word === "endif") {
      keep.pop();
    } else {
      throw new Error(`#${word} means nothing`);
    }
    return false;
  });
  if (keep.length > 0) throw new Error("an #if has no #endif");
  if (marks === 0) throw new Error("there is no #if, so parts that should be left out would stay");
  return lines.join("\n");
}
