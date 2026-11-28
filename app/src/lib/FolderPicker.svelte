<script lang="ts">
  import { api, type Folder, type SharedDrive } from "./api";
  import TreeNode from "./TreeNode.svelte";

  type Props = { email: string; selected: Folder | null; onselect: (f: Folder) => void };
  let { email, selected, onselect }: Props = $props();

  type Tab = "mine" | "shared-drives" | "shared-with-me";
  let tab = $state<Tab>("mine");
  let link = $state("");
  let linkError = $state("");
  let newName = $state("");
  let creating = $state(false);
  let createError = $state("");
  let reload = $state<{ id: string; n: number } | null>(null);

  const myDrive: Folder = { id: "root", name: "Drive của tôi", driveId: null, resourceKey: null };

  let roots = $state<Folder[] | null>(null);
  let rootsError = $state("");

  async function loadRoots(t: Tab, account: string) {
    roots = null;
    rootsError = "";
    try {
      if (t === "shared-drives") {
        const drives: SharedDrive[] = await api.sharedDrives(account);
        roots = drives.map((d) => ({ id: d.id, name: d.name, driveId: d.id, resourceKey: null }));
      } else if (t === "shared-with-me") {
        roots = await api.sharedWithMe(account);
      }
    } catch (e) {
      rootsError = String(e);
    }
  }

  $effect(() => {
    if (tab !== "mine") loadRoots(tab, email);
  });

  async function openLink() {
    linkError = "";
    try {
      onselect(await api.resolveLink(email, link));
      link = "";
    } catch (e) {
      linkError = String(e);
    }
  }

  async function create() {
    if (!selected) return;
    creating = true;
    createError = "";
    try {
      const f = await api.createFolder(email, selected.id, newName);
      // Thư mục mới nằm cùng drive với thư mục cha.
      const parent = selected;
      onselect({ ...f, driveId: f.driveId ?? parent.driveId });
      reload = { id: parent.id, n: (reload?.n ?? 0) + 1 };
      newName = "";
    } catch (e) {
      createError = String(e);
    } finally {
      creating = false;
    }
  }
</script>

<div class="picker">
  <div class="tabs">
    <button class:active={tab === "mine"} onclick={() => (tab = "mine")}>Drive của tôi</button>
    <button class:active={tab === "shared-drives"} onclick={() => (tab = "shared-drives")}>
      Drive dùng chung
    </button>
    <button class:active={tab === "shared-with-me"} onclick={() => (tab = "shared-with-me")}>
      Được chia sẻ với tôi
    </button>
  </div>

  <form
    class="link"
    onsubmit={(e) => {
      e.preventDefault();
      openLink();
    }}
  >
    <input bind:value={link} placeholder="Dán link thư mục Google Drive…" />
    <button type="submit" disabled={!link.trim()}>Mở link</button>
  </form>
  {#if linkError}<p class="err">{linkError}</p>{/if}

  <ul class="tree">
    {#key `${email}|${tab}`}
      {#if tab === "mine"}
        <TreeNode {email} folder={myDrive} selectedId={selected?.id ?? null} {onselect} {reload} open />
      {:else if rootsError}
        <li class="err">{rootsError}</li>
      {:else if roots === null}
        <li class="muted">Đang tải…</li>
      {:else if roots.length === 0}
        <li class="muted">(trống)</li>
      {:else}
        {#each roots as r (r.id)}
          <TreeNode {email} folder={r} selectedId={selected?.id ?? null} {onselect} {reload} />
        {/each}
      {/if}
    {/key}
  </ul>

  <div class="footer">
    <span>Đã chọn: <strong>{selected ? selected.name : "chưa chọn"}</strong></span>
    {#if selected}
      <form
        class="create"
        onsubmit={(e) => {
          e.preventDefault();
          create();
        }}
      >
        <input bind:value={newName} placeholder="Tên thư mục mới" />
        <button type="submit" disabled={creating || !newName.trim()}>+ Tạo trong thư mục đã chọn</button>
      </form>
    {/if}
  </div>
  {#if createError}<p class="err">{createError}</p>{/if}
</div>

<style>
  .picker {
    border: 1px solid var(--border);
    border-radius: 8px;
    padding: 0.75rem;
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
  }
  .tabs {
    display: flex;
    gap: 0.25rem;
  }
  .tabs button.active {
    background: var(--accent);
    color: white;
    border-color: var(--accent);
  }
  .link,
  .create {
    display: flex;
    gap: 0.5rem;
  }
  .link input {
    flex: 1;
  }
  .tree {
    list-style: none;
    margin: 0;
    padding: 0.25rem;
    height: 320px;
    overflow: auto;
    border: 1px solid var(--border);
    border-radius: 6px;
  }
  .footer {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 0.5rem;
    flex-wrap: wrap;
  }
  .muted {
    color: var(--muted);
  }
  .err {
    color: var(--danger);
    margin: 0;
  }
</style>
