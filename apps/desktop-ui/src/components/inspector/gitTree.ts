import type { GitStatusEntry } from "../../types";

export interface DirTreeNode {
  dir: string;
  files: GitStatusEntry[];
  children: Record<string, DirTreeNode>;
}

export function buildDirTree(entries: GitStatusEntry[]): DirTreeNode {
  const root: DirTreeNode = { dir: ".", files: [], children: {} };
  for (const entry of entries) {
    const parts = entry.path.split("/");
    let node = root;
    // Walk/create intermediate directory nodes
    for (let i = 0; i < parts.length - 1; i++) {
      const seg = parts.slice(0, i + 1).join("/");
      if (!node.children[seg]) {
        node.children[seg] = { dir: seg, files: [], children: {} };
      }
      node = node.children[seg];
    }
    // If it's a file at root (no subdirs), push to root
    if (parts.length === 1) {
      root.files.push(entry);
    } else {
      node.files.push(entry);
    }
  }
  return root;
}

export function countAllFiles(node: DirTreeNode): number {
  let n = node.files.length;
  for (const child of Object.values(node.children)) {
    n += countAllFiles(child);
  }
  return n;
}
