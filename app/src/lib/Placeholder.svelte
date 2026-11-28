<script lang="ts">
  let { title, phase }: { title: string; phase: number } = $props();
</script>

<h1>{title}</h1>
<p style="color: var(--muted)">Tính năng này sẽ có ở giai đoạn {phase}.</p>
