// Turning a folder dropped from the file manager into the DroppedFile list a
// session is read from, with the same relative paths <input webkitdirectory>
// would give. Used by the sidebar's folder picker and by Comparator's session B.
import type { DroppedFile } from "../../types/session";

export async function readDirectoryEntry(
  entry: FileSystemDirectoryEntry,
  basePath: string,
): Promise<DroppedFile[]> {
  const results: DroppedFile[] = [];
  const reader = entry.createReader();
  const readBatch = (): Promise<FileSystemEntry[]> =>
    new Promise((resolve, reject) => reader.readEntries(resolve, reject));
  let batch: FileSystemEntry[];
  do {
    batch = await readBatch();
    for (const child of batch) {
      if (child.isFile) {
        const file = await new Promise<File>((resolve, reject) =>
          (child as FileSystemFileEntry).file(resolve, reject),
        );
        results.push({
          name: file.name,
          webkitRelativePath: `${basePath}/${file.name}`,
          text: () => file.text(),
        });
      } else if (child.isDirectory) {
        const sub = await readDirectoryEntry(
          child as FileSystemDirectoryEntry,
          `${basePath}/${child.name}`,
        );
        results.push(...sub);
      }
    }
  } while (batch.length > 0);
  return results;
}
