import {
  File,
  FileArchive,
  FileCode,
  FileSymlink,
  FileText,
  Folder,
  Image,
} from "lucide-svelte";

export interface RemoteFileEntry {
  name: string;
  path: string;
  is_dir: boolean;
  size: number;
  permissions: string;
  modified: string;
}

export interface PathCrumb {
  label: string;
  path: string;
}

export const QUICK_BOOKMARKS = [
  { label: "Root", path: "/" },
  { label: "Home", path: "~" },
  { label: "Web", path: "/var/www" },
  { label: "Config", path: "/etc" },
  { label: "Logs", path: "/var/log" },
  { label: "Temp", path: "/tmp" },
] as const;

/** Leading segment that cannot be navigated above ("/", "~" or "."). */
export function pathRoot(path: string): string {
  if (path === "~" || path.startsWith("~/")) return "~";
  if (path.startsWith("/")) return "/";
  return ".";
}

export function parentOf(path: string): string | null {
  const root = pathRoot(path);
  const rest = (root === "/" ? path : path.slice(root.length)).split("/").filter(Boolean);
  if (rest.length === 0) return null;
  rest.pop();
  if (rest.length === 0) return root;
  return root === "/" ? "/" + rest.join("/") : `${root}/${rest.join("/")}`;
}

export function joinRemotePath(dir: string, name: string): string {
  if (dir === "/") return `/${name}`;
  return `${dir.replace(/\/+$/, "")}/${name}`;
}

export function siblingPath(entryPath: string, currentPath: string, newName: string): string {
  const parent = parentOf(entryPath);
  return joinRemotePath(parent ?? currentPath, newName);
}

export function validateEntryName(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) return "Name is required";
  if (trimmed.includes("/") || trimmed.includes("..")) {
    return 'Name cannot contain "/" or ".."';
  }
  return null;
}

export function buildBreadcrumbs(currentPath: string): PathCrumb[] {
  const root = pathRoot(currentPath);
  const crumbs: PathCrumb[] = [{ label: root === "/" ? "/" : root, path: root }];
  const rest = (root === "/" ? currentPath : currentPath.slice(root.length))
    .split("/")
    .filter(Boolean);
  let acc = root === "/" ? "" : root;
  for (const part of rest) {
    acc += "/" + part;
    crumbs.push({ label: part, path: acc });
  }
  return crumbs;
}

const CODE_EXT = new Set([
  "js",
  "ts",
  "py",
  "rs",
  "go",
  "json",
  "yaml",
  "yml",
  "toml",
  "html",
  "css",
  "sh",
  "conf",
  "ini",
]);
const ARCHIVE_EXT = new Set(["zip", "tar", "gz", "tgz", "bz2", "xz", "7z", "zst"]);
const IMAGE_EXT = new Set(["png", "jpg", "jpeg", "svg", "webp", "gif"]);
const TEXT_EXT = new Set(["txt", "md", "log", "csv"]);

export function getFileIcon(entry: RemoteFileEntry) {
  if (entry.is_dir) return Folder;
  if (entry.permissions.startsWith("l")) return FileSymlink;
  const ext = entry.name.includes(".") ? entry.name.split(".").pop()!.toLowerCase() : "";
  if (CODE_EXT.has(ext)) return FileCode;
  if (ARCHIVE_EXT.has(ext)) return FileArchive;
  if (IMAGE_EXT.has(ext)) return Image;
  if (TEXT_EXT.has(ext)) return FileText;
  return File;
}
