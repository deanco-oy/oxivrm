// Keeps the folders of the computer that builds out of dist/. Rust writes them into its error messages, and
// they often contain a person's name.
import { readdirSync, readFileSync } from "node:fs";
import { join, parse } from "node:path";

/** For each kind of folder, where it is. A later one wins, as it can be in one before. */
export function hide(folders) {
  const isWhole = (folder) => parse(folder).root === folder;
  const known = Object.entries(folders).filter(([, folder]) => folder && !isWhole(folder));
  return known.map(([name, folder]) => `--remap-path-prefix=${folder}=/${name}`);
}

/** Whether a text has a path in this home folder, no matter how it is written. */
export function mentions(text, home) {
  const plain = (path) => path.replace(/[\\/]+/g, "/").toLowerCase();
  const folder = plain(`${home}/`);
  return folder !== "/" && plain(text).includes(folder);
}

/** Stops if any file in a folder has a path in this home folder. */
export function check(folder, home) {
  for (const file of readdirSync(folder, { recursive: true, withFileTypes: true })) {
    const path = join(file.parentPath, file.name);
    if (file.isFile() && mentions(readFileSync(path, "utf8"), home)) {
      throw new Error(`${path} contains the path of your home folder. Do not publish it.`);
    }
  }
}
