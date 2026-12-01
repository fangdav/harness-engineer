export function parse(csv: string): string[][] {
  return csv.trim().split("\n").map((row) => row.split(","));
}
