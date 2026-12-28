/**
 * For each row of a flattened tree, its place among its siblings. Screen readers need telling,
 * because only the rows near the screen are there to be counted.
 */
export function siblingPlaces(levels: number[]): { at: number; of: number }[] {
  const places = levels.map(() => ({ at: 1, of: 1 }));
  // The sibling rows seen so far at each level under the current parents.
  const groups: number[][] = [];
  const close = (from: number) => {
    for (const group of groups.splice(from).filter(Boolean)) group.forEach((row, i) => (places[row] = { at: i + 1, of: group.length }));
  };
  levels.forEach((level, row) => {
    close(level + 1);
    (groups[level] ??= []).push(row);
  });
  close(0);
  return places;
}
