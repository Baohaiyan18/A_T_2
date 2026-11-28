import { invoke } from "@tauri-apps/api/core";

export type Account = {
  email: string;
  displayName: string;
  photoLink: string | null;
  usage: number;
  limit: number | null;
  error: string | null;
};

export type Folder = {
  id: string;
  name: string;
  driveId: string | null;
  resourceKey: string | null;
};

export type SharedDrive = { id: string; name: string };

export const api = {
  accounts: () => invoke<Account[]>("account_list"),
  addAccount: () => invoke<Account>("account_add"),
  removeAccount: (email: string) => invoke<void>("account_remove", { email }),
  sharedDrives: (email: string) => invoke<SharedDrive[]>("shared_drives", { email }),
  children: (email: string, f: Folder) =>
    invoke<Folder[]>("folder_children", {
      email,
      folderId: f.id,
      driveId: f.driveId,
      resourceKey: f.resourceKey,
    }),
  sharedWithMe: (email: string) => invoke<Folder[]>("folder_shared_with_me", { email }),
  resolveLink: (email: string, link: string) =>
    invoke<Folder>("folder_resolve_link", { email, link }),
  createFolder: (email: string, parentId: string, name: string) =>
    invoke<Folder>("folder_create", { email, parentId, name }),
};

export function formatBytes(n: number): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (n >= 1024 && i < units.length - 1) {
    n /= 1024;
    i++;
  }
  return `${n.toFixed(i === 0 ? 0 : 1)} ${units[i]}`;
}
