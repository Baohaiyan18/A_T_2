<script lang="ts">
  import { api, type Folder } from "./api";
  import TreeNode from "./TreeNode.svelte";

  type Props = {
    email: string;
    folder: Folder;
    selectedId: string | null;
    onselect: (f: Folder) => void;
    /** Đổi giá trị để buộc nạp lại con của thư mục có id = reload.id. */
    reload: { id: string; n: number } | null;
    open?: boolean;
  };
  let { email, folder, selectedId, onselect, reload, open = false }: Props = $props();

  let expanded = $state(false);
  let children = $state<Folder[] | null>(null);
  let loading = $state(false);
  let error = $state("");

  async function load() {
    loading = true;
    error = "";
    try {
      children = await api.children(email, folder);
    } catch (e) {
      error = String(e);
    } finally {
      loading = false;
    }
  }

  async function toggle() {
    expanded = !expanded;
    if (expanded && children === null) await load();
  }

  $effect(() => {
    if (open && !expanded) toggle();
  });

  $effect(() => {
    if (reload && reload.id === folder.id) {
      expanded = true;
      load();
    }
  });
</script>

<li>
  <div class="row" class:selected={selectedId === folder.id}>
    <button class="twisty" onclick={toggle} aria-label={expanded ? "Thu gọn" : "Mở rộng"}>
      {expanded ? "▾" : "▸"}
    </button>
    <button class="name" onclick={() => onselect(folder)}>📁 {folder.name}</button>
  </div>
  {#if expanded}
    <ul>
      {#if loading}
        <li class="muted">Đang tải…</li>
      {:else if error}
        <li class="err">{error}</li>
      {:else if children && children.length === 0}
        <li class="muted">(không có thư mục con)</li>
      {:else if children}
        {#each children as c (c.id)}
          <TreeNode {email} folder={c} {selectedId} {onselect} {reload} />
        {/each}
      {/if}
    </ul>
  {/if}
</li>

<style>
  ul {
    list-style: none;
    margin: 0;
    padding-left: 1.1rem;
  }
  li {
    margin: 0;
  }
  .row {
    display: flex;
    align-items: center;
    border-radius: 4px;
  }
  .row.selected {
    background: var(--accent-bg);
  }
  button {
    background: none;
    border: none;
    color: inherit;
    font: inherit;
    cursor: pointer;
    padding: 2px 4px;
    text-align: left;
  }
  .twisty {
    width: 1.4rem;
    color: var(--muted);
  }
  .name {
    flex: 1;
  }
  .muted {
    color: var(--muted);
    padding: 2px 4px;
  }
  .err {
    color: var(--danger);
    padding: 2px 4px;
  }
</style>
