/** Windows long paths carry `\\?\`, which means nothing to a person. Display only:
 * what is stored and what is given to Rust keeps the prefix. Works on a path and on
 * a sentence that holds one. */
export function plainPath(text: string): string {
  return text.replace(/\\\\\?\\UNC\\/g, "\\\\").replace(/\\\\\?\\/g, "");
}
