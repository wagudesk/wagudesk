<script>
  // What the assistant keeps (docs/MEMORY.md §7, lot 4): the member's own
  // memory and the team's, each file, its history (with the conversation
  // that wrote it), undo, and the members' proposals for the team's. Also
  // the « Configuration » view of BACKGROUND.md §5. Files: no editor (M11):
  // to change them, ask the assistant, or the code workspace / GitHub; a
  // memory in cards has the card editor (lot 5, M12, below).
  // Memory content may come from a web page the assistant read: Markdown
  // goes through md.js (raw HTML as text, safe links, DOMPurify), the rest
  // is text, never {@html}.
  // Memory as cards (docs/MEMORY.md §12.6, lot 4, AGENT_MEMORY_CARDS only):
  // a memory in cards shows its cards (by kind, filters, search, the
  // prompt's gauge, a reader with the card's history and « Revenir à cette
  // version »); one not in cards yet offers the migration (preview, then
  // the one commit). Without the flag (GET cards: 404), the files as before.
  // Lot 5 (M12): a card's editor in the reader (« Enregistrer », or
  // « Proposer » for a member on the team's), « Nouvelle fiche »,
  // « Supprimer »; the members' card proposals field by field (before /
  // after, the body's diff), a conflict as base / main / proposal with
  // « Remplacer par la proposition », « Tout accepter » per member.
  import { untrack } from 'svelte'
  import { page } from '$app/state'
  import { goto } from '$app/navigation'
  import { base } from '#lib/base.js'
  import { api, size } from '#lib/api.js'
  import Icon from '#lib/Icon.svelte'
  import Markdown from '#lib/Markdown.svelte'
  import MemoryImport from '#lib/MemoryImport.svelte'

  const scope = $derived(page.url.searchParams.get('scope') === 'team' ? 'team' : 'me')
  const sel = $derived(page.url.searchParams.get('path') || '')
  const cardSel = $derived(page.url.searchParams.get('card') || '')
  // A memory in cards still has files (settings, attachments): this view.
  const filesView = $derived(page.url.searchParams.get('vue') === 'fichiers')

  let data = $state(null)
  let file = $state(null)
  let entries = $state([])
  let props = $state(null)
  let error = $state('')
  let fileError = $state('')
  let busy = $state(false)
  let notice = $state('')
  // The latest request wins (tabs and files change fast).
  let seq = 0

  const href = (s, p) => `${base}/memoire?scope=${s}${p ? `&path=${encodeURIComponent(p)}` : ''}`
  const hrefCard = (s, id) => `${base}/memoire?scope=${s}${id ? `&card=${encodeURIComponent(id)}` : ''}`
  const hrefFiles = (s) => `${base}/memoire?scope=${s}&vue=fichiers`
  const SETTINGS = 'assistant/assistant.toml'
  const PERMISSIONS = 'assistant/permissions.toml'
  const isCommon = (p) => p.startsWith('common/')

  async function loadFiles(s) {
    const n = ++seq
    error = ''
    try {
      const d = await api.memoryFiles(s)
      if (n === seq) data = d
    } catch (e) { if (n === seq) { data = null; error = e.message } }
    if (s === 'team') loadProposals()
    else props = null
    await loadCards(s, n)
  }

  // Memory as cards (docs/MEMORY.md §12): `cards` is GET /{scope}/cards
  // (null: not enabled for this team, 404, or failed: the files' page).
  // A member's own memory that passed in cards by itself says so (Q4),
  // with « Annuler ».
  let cards = $state(null)
  let passed = $state(null)
  const SEEN = 'wgd-fiches-vu'
  async function loadCards(s, n) {
    try {
      const c = await api.memoryCards(s)
      let seen = ''
      try { seen = localStorage.getItem(SEEN) || '' } catch {}
      if (n !== seq) return
      cards = c
      passed = s === 'me' && c.in_cards && c.migration?.auto && !c.migration.undone && c.migration.commit !== seen ? c.migration : null
    } catch { if (n === seq) { cards = null; passed = null } }
  }
  const inCards = $derived(!!cards?.in_cards)
  const showCards = $derived(inCards && !filesView)

  function dismiss() {
    try { localStorage.setItem(SEEN, passed.commit) } catch {}
    passed = null
  }

  // « Revenir aux fichiers » (and the notice's « Annuler »): the migration
  // undone (byte for byte when nothing changed since), else the files
  // rewritten from the cards.
  async function unmigrate() {
    const s = scope
    if (!confirm(s === 'me'
      ? 'Remettre votre mémoire en fichiers, comme avant ? Elle ne repassera pas en fiches toute seule.'
      : 'Remettre la mémoire de l\'équipe en fichiers (context.md, notes) ? Ce qui a changé dans les fiches depuis le passage est gardé : il est réécrit dans les fichiers.')) return
    busy = true
    error = ''
    notice = ''
    try {
      await api.memoryUnmigrate(s)
      notice = s === 'me'
        ? 'Votre mémoire est revenue aux fichiers, comme avant. Elle ne repassera pas en fiches toute seule.'
        : 'La mémoire de l\'équipe est revenue aux fichiers.'
      passed = null
      await loadFiles(s)
      await loadSel(s, sel)
    } catch (err) { error = err.message } finally { busy = false }
  }

  // The migration (§12.5): its preview first (nothing written), then the
  // one commit, on the memory as the preview read it (`expect`).
  let preview = $state(null)
  async function openPreview() {
    busy = true
    error = ''
    notice = ''
    try { preview = await api.memoryMigrate(scope, { dry_run: true }) } catch (err) { error = err.message } finally { busy = false }
  }
  async function migrate() {
    const s = scope
    busy = true
    error = ''
    notice = ''
    try {
      notice = (await api.memoryMigrate(s, { dry_run: false, expect: preview.commit })).message
      preview = null
      await loadFiles(s)
    } catch (err) {
      error = err.message
      // The memory moved: show the new preview.
      if (err.status === 409 && !preview?.blocked) { try { preview = await api.memoryMigrate(s, { dry_run: true }) } catch {} }
    } finally { busy = false }
  }

  const KINDS = [['fait', 'Faits', 'Fait'], ['preference', 'Préférences', 'Préférence'], ['note', 'Notes', 'Note'], ['skill', 'Skills', 'Skill'], ['tache', 'Tâches', 'Tâche']]
  const KIND = Object.fromEntries(KINDS.map(([k, , one]) => [k, one]))
  const byKindOf = (list) => KINDS.map(([k, label]) => [k, label, list.filter((c) => c.kind === k)]).filter(([, , l]) => l.length)
  const previewGroups = $derived(preview ? byKindOf(preview.cards ?? []) : [])

  // The cards: filters and search in the page (a few hundred at most).
  let q = $state('')
  let kindF = $state('')
  let tagF = $state('')
  let pinF = $state(false)
  let brokenF = $state(false)
  let sortAz = $state(false)
  const fold = (t) => (t || '').normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()
  const all = $derived(cards?.cards ?? [])
  const titlesOnly = $derived(new Set(cards?.budget?.titles ?? []))
  const allTags = $derived([...new Set(all.flatMap((c) => c.tags))].sort((a, b) => a.localeCompare(b)))
  const nBroken = $derived(all.filter((c) => c.broken).length)
  const counts = $derived(Object.fromEntries(KINDS.map(([k]) => [k, all.filter((c) => c.kind === k).length])))
  const when = (c) => c.updated || c.created || ''
  const shown = $derived.by(() => {
    const f = fold(q.trim())
    const list = all.filter((c) => (!kindF || c.kind === kindF) && (!tagF || c.tags.includes(tagF)) && (!pinF || c.pin) && (!brokenF || c.broken)
      && (!f || fold(c.title).includes(f) || fold(c.body).includes(f) || fold(c.id).includes(f)))
    return list.sort((a, b) => sortAz ? a.title.localeCompare(b.title) : when(b).localeCompare(when(a)) || a.title.localeCompare(b.title))
  })
  const groupsShown = $derived(byKindOf(shown))
  const filtered = $derived(!!(q.trim() || kindF || tagF || pinF || brokenF))
  function clearFilters() { q = ''; kindF = ''; tagF = ''; pinF = false; brokenF = false }
  const excerpt = (c) => (c.body || '').replace(/[#*_`>[\]]/g, '').replace(/\s+/g, ' ').trim().slice(0, 160)
  const kio = (n) => `${(n / 1024).toFixed(1).replace('.', ',').replace(/,0$/, '')} Ko`
  const SOURCE = { conversation: 'une conversation', tache: 'une tâche', page: 'la page Mémoire', migration: 'le passage en fiches', import: 'un autre assistant (import)', main: 'à la main' }

  // Import from another assistant (docs/BACKLOG.md 16): one's own memory,
  // the team's by an admin (MemoryImport.svelte).
  let importing = $state(null)
  const canImport = $derived(scope === 'me' || !!data?.can_undo)
  async function imported(message) {
    const s = importing
    importing = null
    notice = message
    await loadFiles(s)
  }

  // The card read: its text (the header left out: shown as fields), its
  // history, an old version shown on demand.
  const card = $derived(all.find((c) => c.id === cardSel) ?? null)
  let cardText = $state(null)
  let cardLog = $state([])
  let cardErr = $state('')
  let oldVer = $state(null)
  let cseq = 0
  async function loadCard(s, id, list) {
    const n = ++cseq
    cardText = null
    cardLog = []
    cardErr = ''
    oldVer = null
    if (editing?.id || id) editing = null
    const c = list?.find((x) => x.id === id)
    if (!c) return
    try {
      const f = await api.memoryFile(s, c.path)
      if (n === cseq) cardText = f.content
    } catch (e) { if (n === cseq) cardErr = e.message }
    try {
      const l = await api.memoryLog(s, c.path)
      if (n === cseq) cardLog = l
    } catch (e) { if (n === cseq) cardErr ||= e.message }
  }
  $effect(() => { const s = scope, id = cardSel, list = cards?.cards; untrack(() => loadCard(s, id, list)) })
  // A card's text without its header (`---` … `---`).
  const bodyOf = (t) => { const m = /^﻿?[\r\n]*---[ \t]*\r?\n[\s\S]*?\r?\n---[ \t]*(\r?\n|$)/.exec(t || ''); return m ? t.slice(m[0].length) : (t || '') }

  async function viewVersion(e) {
    if (oldVer?.commit === e.commit) { oldVer = null; return }
    try { oldVer = { commit: e.commit, text: (await api.memoryFile(scope, card.path, e.commit)).content } } catch (err) { oldVer = { commit: e.commit, error: err.message } }
  }

  // « Revenir à cette version » (§12.4): a new commit with the card's text
  // then; a member on the team's proposes it (one card's proposal).
  const proposeOnly = $derived(scope === 'team' && !data?.can_undo)
  async function restore(e) {
    const c = card
    if (!confirm(proposeOnly
      ? `Proposer de remettre « ${c.title} » telle qu'elle était le ${e.date} ? Un admin de l'équipe accepte avant que ça s'applique.`
      : `Remettre « ${c.title} » telle qu'elle était le ${e.date} ? Un nouveau changement l'écrit ; l'historique garde tout.`)) return
    busy = true
    error = ''
    notice = ''
    try {
      notice = (await api.memoryRestore(scope, c.id, e.commit, cards?.commit)).message
      await loadFiles(scope)
    } catch (err) { error = err.message } finally { busy = false }
  }

  // The cards' editor (§12.6, M12, lot 5): in the reader, the card as the
  // list read it (`expect`: the list's commit; a member's own pending
  // proposal for it: as she proposed it, at its head). A skill's or a
  // task's text only (a task's schedule: its page).
  let editing = $state(null)
  let mdPreview = $state(false)
  const EDIT_KINDS = [['fait', 'Fait'], ['preference', 'Préférence'], ['note', 'Note']]
  const KIND_HINT = {
    fait: 'Ce qui est vrai (horaires, offre, qui fait quoi) : une ou deux phrases, en entier dans le prompt.',
    preference: 'Comment faire (le ton, un format aimé, une règle de la maison) : une ou deux phrases, en entier dans le prompt.',
    note: 'Le détail d\'un sujet : l\'assistant en voit le titre et la lit au besoin (en entier si elle est épinglée).',
  }
  const special = (k) => k === 'skill' || k === 'tache'
  // A member's own card proposals (the team's), by card.
  const myProps = $derived(scope === 'team' && props && !props.can_decide ? Object.fromEntries((props.proposals ?? []).filter((p) => p.card && p.mine).map((p) => [p.card, p])) : {})
  const myProp = $derived(card ? myProps[card.id] ?? null : null)
  const proposedIds = $derived(new Set(scope === 'team' ? (props?.proposals ?? []).filter((p) => p.card).map((p) => p.card) : []))
  const taskHref = (path) => `${base}/activite/tache?scope=${scope}&path=${encodeURIComponent(path)}`

  function startEdit() {
    const c = card, p = myProp?.after
    error = ''
    notice = ''
    mdPreview = false
    editing = { id: c.id, kind: p?.kind ?? c.kind, title: p?.title ?? c.title, tags: (p?.tags ?? c.tags).join(', '), pin: p?.pin ?? c.pin, body: p ? p.body : bodyOf(cardText), expect: myProp ? myProp.head : cards?.commit, path: c.path }
  }
  function startNew() {
    error = ''
    notice = ''
    mdPreview = false
    editing = { id: null, kind: EDIT_KINDS.some(([k]) => k === kindF) ? kindF : 'fait', title: '', tags: '', pin: false, body: '' }
  }
  async function save() {
    const e = editing, s = scope
    const fields = special(e.kind) ? { body: e.body } : { title: e.title, kind: e.kind, tags: e.tags.split(',').map((t) => t.trim()).filter(Boolean), pin: e.pin, body: e.body }
    busy = true
    error = ''
    notice = ''
    try {
      const r = e.id ? await api.memoryCardEdit(s, e.id, { ...fields, expect: e.expect }) : await api.memoryCardAdd(s, fields)
      editing = null
      notice = r.message
      await loadFiles(s)
      if (!e.id && r.status === 'saved') await goto(hrefCard(s, r.id))
    } catch (err) {
      // Changed since it was opened: the card as it is now (the server says
      // so; loadFiles clears the error, set after it).
      if (err.status === 409 && e.id) { editing = null; await loadFiles(s) }
      error = err.message
    } finally { busy = false }
  }
  async function removeCard() {
    const c = card
    if (!confirm(proposeOnly
      ? `Proposer de supprimer « ${c.title} » ? Un admin de l'équipe confirme avant qu'elle disparaisse.`
      : `Supprimer « ${c.title} » ? L'assistant ne la verra plus ; l'historique de la mémoire la garde.`)) return
    busy = true
    error = ''
    notice = ''
    try {
      const r = await api.memoryCardDelete(scope, c.id, myProp ? myProp.head : cards?.commit)
      notice = r.message
      if (r.status === 'saved') await goto(hrefCard(scope))
      await loadFiles(scope)
    } catch (err) {
      if (err.status === 409) await loadFiles(scope)
      error = err.message
    } finally { busy = false }
  }

  // The members' card proposals (§12.4): by member, each one field by
  // field and its body's diff; a conflict shows base / main / proposal.
  const isCardProp = (p) => !!(p.card && p.change)
  const byMember = $derived.by(() => {
    const g = new Map()
    for (const p of props?.proposals ?? []) if (isCardProp(p)) { if (!g.has(p.login)) g.set(p.login, []); g.get(p.login).push(p) }
    return [...g]
  })
  const otherProps = $derived((props?.proposals ?? []).filter((p) => !isCardProp(p)))
  const propTitle = (p) => p.after?.title ?? p.before?.title ?? p.card
  const CHANGE = { added: 'nouvelle fiche', modified: 'modifiée', deleted: 'suppression' }
  const FIELDS = [['title', 'Titre'], ['kind', 'Genre'], ['tags', 'Étiquettes'], ['pin', 'Épinglée']]
  const fieldText = (k, v) => k === 'kind' ? (KIND[v] ?? v) : k === 'tags' ? (v?.length ? v.join(', ') : '—') : k === 'pin' ? (v ? 'oui' : 'non') : (v || '—')
  const fieldRows = (p) => !p.before || !p.after || special(p.after.kind) ? [] : FIELDS.filter(([k]) => JSON.stringify(p.before[k]) !== JSON.stringify(p.after[k])).map(([k, label]) => ({ label, from: fieldText(k, p.before[k]), to: fieldText(k, p.after[k]) }))
  // Two texts line by line (the longest common subsequence), changed lines
  // with two lines around them, the rest as « … ».
  function lineDiff(a, b) {
    const split = (t) => (t || '').replace(/\s+$/, '') ? (t || '').replace(/\s+$/, '').split('\n').map((l) => l.replace(/\r$/, '')) : []
    const x = split(a), y = split(b), n = x.length, m = y.length
    let out = []
    if (n * m > 4e6) out = [...x.map((t) => ({ k: 'del', t })), ...y.map((t) => ({ k: 'add', t }))]
    else {
      const L = Array.from({ length: n + 1 }, () => new Uint32Array(m + 1))
      for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--) L[i][j] = x[i] === y[j] ? L[i + 1][j + 1] + 1 : Math.max(L[i + 1][j], L[i][j + 1])
      let i = 0, j = 0
      while (i < n && j < m) {
        if (x[i] === y[j]) { out.push({ k: 'ctx', t: x[i] }); i++; j++ } else if (L[i + 1][j] >= L[i][j + 1]) out.push({ k: 'del', t: x[i++] })
        else out.push({ k: 'add', t: y[j++] })
      }
      while (i < n) out.push({ k: 'del', t: x[i++] })
      while (j < m) out.push({ k: 'add', t: y[j++] })
    }
    const near = out.map((l, i) => out.slice(Math.max(0, i - 2), i + 3).some((o) => o.k !== 'ctx'))
    const shown = []
    out.forEach((l, i) => { if (near[i]) shown.push(l); else if (shown.at(-1)?.k !== 'gap') shown.push({ k: 'gap' }) })
    return shown
  }

  // An admin decides one card's proposal: accept, reject, or replace (a conflict).
  let report = $state(null)
  async function decideCard(p, action) {
    const t = propTitle(p)
    const q = {
      accept: `Accepter « ${t} », proposée par ${p.login} ? Elle entre dans la mémoire de l'équipe.`,
      reject: `Refuser « ${t} », proposée par ${p.login} ? La proposition est abandonnée.`,
      replace: `Remplacer « ${t} » dans la mémoire de l'équipe par la proposition de ${p.login} ? Ce qui a changé dans la mémoire depuis est remplacé (l'historique le garde).`,
    }[action]
    if (!confirm(q)) return
    busy = true
    error = ''
    notice = ''
    report = null
    try {
      notice = (await api.decideCard(p.login, p.card, action, p.head, p.main)).message
      await loadFiles(scope)
    } catch (err) {
      error = err.message
      if (err.status === 409) loadProposals()
    } finally { busy = false }
  }
  // « Tout accepter » / « Tout refuser » for a member: branch by branch, each
  // at the head shown; a conflict is left for its own decision; said per card.
  async function decideAll(login, accept) {
    const list = byMember.find(([l]) => l === login)?.[1] ?? []
    if (!confirm(accept
      ? `Accepter les ${list.length} propositions de ${login}, une par une ? Celles qui ont un conflit restent à trancher.`
      : `Refuser les ${list.length} propositions de ${login} ?`)) return
    busy = true
    error = ''
    notice = ''
    report = null
    const lines = []
    for (const p of list) {
      const title = propTitle(p)
      if (accept && p.conflict) { lines.push({ title, ok: false, text: 'pas acceptée : elle a changé dans la mémoire depuis, à trancher seule (« Remplacer par la proposition » ou « Refuser »)' }); continue }
      try {
        await api.decideCard(p.login, p.card, accept ? 'accept' : 'reject', p.head)
        lines.push({ title, ok: true, text: !accept ? 'refusée' : p.same ? 'déjà dans la mémoire, close' : 'acceptée' })
      } catch (err) { lines.push({ title, ok: false, text: `pas ${accept ? 'acceptée' : 'refusée'} : ${err.message}` }) }
    }
    report = { login, lines }
    try { await loadFiles(scope) } finally { busy = false }
  }

  async function loadProposals() {
    try { props = await api.proposals() } catch (e) { props = { error: e.message, proposals: [] } }
  }

  let fseq = 0
  async function loadSel(s, p) {
    const n = ++fseq
    fileError = ''
    file = null
    entries = []
    try {
      if (p && p !== PERMISSIONS) {
        const f = await api.memoryFile(s, p)
        if (n === fseq) file = f
      }
    } catch (e) { if (n === fseq) fileError = e.message }
    if (p && isCommon(p)) return
    try {
      const l = await api.memoryLog(s, p)
      if (n === fseq) entries = l
    } catch (e) { if (n === fseq) fileError ||= e.message }
  }

  $effect(() => { const s = scope; untrack(() => { preview = null; loadFiles(s) }) })
  $effect(() => { const s = scope, p = sel; untrack(() => loadSel(s, p)) })

  // The files, grouped as people think of them.
  function group(p, s) {
    if (p === SETTINGS || p === PERMISSIONS) return 'Réglages'
    if (p === 'context.md' || p === 'assistant/context.md') return 'Contexte'
    const notes = s === 'me' ? 'notes/' : 'assistant/notes/'
    if (p.startsWith(notes) && p.endsWith('.md') && p.split('/').at(-1).toLowerCase() !== 'readme.md') return 'Notes'
    if (p.startsWith('skills/')) return 'Skills'
    return 'Autres'
  }
  const GROUPS = ['Réglages', 'Contexte', 'Notes', 'Skills', 'Skills communs (wagudesk)', 'Autres']
  const groups = $derived.by(() => {
    if (!data) return []
    const g = Object.fromEntries(GROUPS.map((n) => [n, []]))
    for (const f of data.files) g[group(f.path, scope)].push(f)
    for (const c of data.settings?.common ?? []) g['Skills communs (wagudesk)'].push({ path: c.path, label: c.name, title: c.description })
    return GROUPS.map((n) => [n, g[n].sort((a, b) => a.path.localeCompare(b.path))]).filter(([, l]) => l.length)
  })

  const settings = $derived(data?.settings ?? null)
  const md = $derived(file && /\.(md|markdown)$/i.test(file.path))

  async function undo(e) {
    const what = scope === 'me' ? 'Oublier' : 'Annuler'
    if (!confirm(`${what} « ${e.subject} » (${e.date}) ? Un nouveau changement le défait ; l'historique le garde.`)) return
    busy = true
    error = ''
    notice = ''
    try {
      await api.memoryRevert(scope, e.commit)
      notice = scope === 'me' ? 'Oublié : l\'assistant ne le saura plus à partir du prochain message.' : 'Annulé dans la mémoire de l\'équipe.'
      await loadFiles(scope)
      await loadSel(scope, sel)
    } catch (err) { error = err.message } finally { busy = false }
  }

  async function decide(p, accept) {
    const what = p.card ? `la fiche « ${p.card} » proposée par ${p.login}` : `la proposition de ${p.login}`
    if (!confirm(accept ? `Accepter ${what} ? Elle entre dans la mémoire de l'équipe.` : `Refuser ${what} ? Elle est abandonnée.`)) return
    busy = true
    error = ''
    notice = ''
    try {
      notice = (await api.decide(p.login, accept, p.head, p.card)).message
      await loadFiles(scope)
      await loadSel(scope, sel)
    } catch (err) { error = err.message } finally { busy = false }
  }

  const STATUS = { A: 'ajouté', M: 'modifié', D: 'supprimé' }
  // A unified diff as people read it: per file, its lines added, removed
  // or kept (around a change); git's headers left out. A line both removed
  // and added in the same block (an end of line, a move) counts as kept.
  function diffFiles(d) {
    const files = []
    let file = null, hunk = []
    const flush = () => {
      if (!file || !hunk.length) { hunk = []; return }
      const norm = (t) => t.replace(/\r$/, '').trimEnd()
      const added = new Set(hunk.filter((l) => l.k === 'add').map((l) => norm(l.t)))
      const removed = new Set(hunk.filter((l) => l.k === 'del').map((l) => norm(l.t)))
      const seen = new Set()
      for (const l of hunk) {
        const same = (l.k === 'add' && removed.has(norm(l.t))) || (l.k === 'del' && added.has(norm(l.t)))
        if (same) { if (l.k === 'add' || seen.has(norm(l.t))) continue; seen.add(norm(l.t)); file.lines.push({ k: 'ctx', t: l.t }); continue }
        file.lines.push(l)
      }
      if (file.lines.length && file.lines.at(-1).k !== 'gap') file.lines.push({ k: 'gap' })
      hunk = []
    }
    for (const raw of (d || '').split('\n')) {
      if (raw.startsWith('diff --git') || raw.startsWith('index ') || raw.startsWith('new file') || raw.startsWith('deleted file')) continue
      if (raw.startsWith('--- ')) { flush(); continue }
      if (raw.startsWith('+++ ')) { file = { path: raw.slice(4).replace(/^b\//, ''), lines: [] }; files.push(file); continue }
      if (raw.startsWith('@@')) { flush(); continue }
      if (!file) continue
      if (raw.startsWith('+')) hunk.push({ k: 'add', t: raw.slice(1) })
      else if (raw.startsWith('-')) hunk.push({ k: 'del', t: raw.slice(1) })
      else if (raw.startsWith(' ')) hunk.push({ k: 'ctx', t: raw.slice(1) })
    }
    flush()
    for (const f of files) if (f.lines.at(-1)?.k === 'gap') f.lines.pop()
    return files.filter((f) => f.lines.some((l) => l.k === 'add' || l.k === 'del'))
  }
</script>

<!-- A card's proposal: what it changes (fields, then the body's diff). -->
{#snippet propChange(p)}
  {#if p.change === 'added' && p.after}
    <p class="small pfields">{KIND[p.after.kind] ?? p.after.kind}{#if p.after.tags?.length} · étiquettes : {p.after.tags.join(', ')}{/if}{#if p.after.pin} · épinglée{/if}</p>
    <div class="content pbody"><Markdown text={p.after.body} /></div>
  {:else if p.change === 'deleted'}
    <p class="small">La fiche disparaît de la mémoire de l'équipe. Son texte aujourd'hui :</p>
    <pre class="vbody">{p.before?.body ?? ''}</pre>
  {:else}
    {@const rows = fieldRows(p)}
    {@const lines = lineDiff(p.before?.body, p.after?.body)}
    {#if rows.length}
      <dl class="frows">{#each rows as r (r.label)}<dt>{r.label}</dt><dd><span class="from">{r.from}</span> → <span class="to">{r.to}</span></dd>{/each}</dl>
    {/if}
    {#if lines.some((l) => l.k === 'add' || l.k === 'del')}
      <div class="diff">
        <div class="dfile"><div class="dpath">Texte : avant / après</div>
          {#each lines as l, i (i)}
            {#if l.k === 'gap'}<div class="dl gap" aria-hidden="true">…</div>
            {:else}<div class="dl {l.k}"><span class="sign" aria-label={l.k === 'add' ? 'ajouté' : l.k === 'del' ? 'retiré' : 'inchangé'}>{l.k === 'add' ? '+' : l.k === 'del' ? '−' : ''}</span><span class="dt">{l.t || ' '}</span></div>{/if}
          {/each}
        </div>
      </div>
    {:else if !rows.length}
      <p class="muted small">Le même texte.</p>
    {/if}
  {/if}
{/snippet}

<div class="page">
  <div class="col">
    <h1><Icon name="brain" size={22} /> Mémoire</h1>
    {#if showCards}
      <p class="lead">
        Ce que l'assistant retient de vous et de l'équipe, une fiche par chose retenue. Modifiez une fiche ici ou demandez-le à l'assistant ;
        pour l'équipe, un membre propose et un admin accepte.
      </p>
    {:else if inCards}
      <p class="lead">
        Les fichiers de la mémoire : réglages, pièces jointes, autres fichiers. Les fiches se modifient dans « Les fiches » ;
        ces fichiers-ci, en le demandant à l'assistant, ou depuis l'espace de code ou GitHub.
      </p>
    {:else if cards}
      <p class="lead">
        Ce que l'assistant retient de vous et de l'équipe, et d'où ça vient, encore en fichiers. Une fois la mémoire passée en fiches,
        chaque fiche se modifie ici ; d'ici là, demandez à l'assistant, ou passez par l'espace de code ou GitHub pour l'équipe.
      </p>
    {:else}
      <p class="lead">
        Ce que l'assistant retient de vous et de l'équipe, et d'où ça vient. Pour changer quelque chose, demandez-le à l'assistant ;
        pour l'équipe, aussi depuis l'espace de code ou GitHub. Ici, on relit, on annule et on tranche les propositions : pas d'éditeur.
      </p>
    {/if}

    <div class="tabs" role="tablist">
      <a role="tab" aria-selected={scope === 'me'} class:on={scope === 'me'} href={href('me')}>Ma mémoire</a>
      <a role="tab" aria-selected={scope === 'team'} class:on={scope === 'team'} href={href('team')}>Équipe</a>
    </div>

    {#if error}<div class="fail"><Icon name="alert" size={15} /> {error}</div>{/if}
    {#if notice}<div class="done"><Icon name="check" size={15} /> {notice}</div>{/if}
    {#if scope === 'me' && passed}
      <div class="passed" role="status">
        <Icon name="brain" size={16} />
        <p><strong>Votre mémoire est passée en fiches.</strong> Ce que l'assistant retenait de vous (context.md, notes) est rangé en fiches, une par chose retenue ; le texte n'a pas changé.</p>
        <div class="pact">
          <button class="btn ghost sm" disabled={busy} onclick={unmigrate}>Annuler</button>
          <button class="btn ghost sm" onclick={dismiss}>Fermer</button>
        </div>
      </div>
    {/if}

    {#if report}
      <div class="report" role="status">
        <strong>Propositions de {report.login}, une par une :</strong>
        <ul>{#each report.lines as l, i (i)}<li class:ko={!l.ok}><Icon name={l.ok ? 'check' : 'alert'} size={13} /> « {l.title} » : {l.text}</li>{/each}</ul>
        <button class="btn ghost sm" onclick={() => (report = null)}>Fermer</button>
      </div>
    {/if}

    {#if scope === 'team' && props}
      <section class="props">
        <h2>Propositions</h2>
        {#if props.error}
          <p class="muted">{props.error}</p>
        {:else if !props.proposals.length}
          <p class="muted">Aucune proposition en attente.{props.can_decide ? '' : ' Ce que vous demandez à l\'assistant de retenir pour l\'équipe devient une proposition qu\'un admin accepte.'}</p>
        {/if}
        {#each byMember as [login, list] (login)}
          <div class="pmember">
            <div class="pmhead">
              <strong>{props.can_decide ? `Fiches proposées par ${login}` : 'Vos fiches proposées'}</strong> <span class="tag">{list.length}</span>
              {#if !props.can_decide}<span class="tag">Votre proposition attend un admin</span>{/if}
              {#if props.can_decide && list.length > 1}
                <span class="pmall">
                  <button class="btn ghost sm" disabled={busy} onclick={() => decideAll(login, true)}>Tout accepter</button>
                  <button class="btn ghost sm" disabled={busy} onclick={() => decideAll(login, false)}>Tout refuser</button>
                </span>
              {/if}
            </div>
            {#each list as p (p.branch)}
              <div class="prop cprop" class:conflict={p.conflict} data-card={p.card}>
                <div class="phead">
                  <strong class="ptitle2">{propTitle(p)}</strong>
                  <span class="chip" class:add={p.change === 'added'} class:bad={p.change === 'deleted'}>{CHANGE[p.change] ?? p.change}</span>
                  {#if p.after?.kind || p.before?.kind}<span class="chip kind">{KIND[(p.after ?? p.before).kind]}</span>{/if}
                  {#if p.same}<span class="chip">déjà dans la mémoire</span>{/if}
                  {#if p.conflict}<span class="chip warn">a changé dans la mémoire depuis</span>{/if}
                </div>
                {#if p.conflict}
                  <p class="small">Depuis cette proposition, la fiche a changé dans la mémoire de l'équipe. Les trois versions :</p>
                  <div class="three">
                    {#each [['Avant la proposition', p.base], ['Dans la mémoire maintenant', p.before], ['La proposition', p.after]] as [label, v] (label)}
                      <div class="ver">
                        <div class="vlabel">{label}</div>
                        {#if v}
                          <div class="vtitle">{v.title}{#if v.tags?.length} <span class="tag">{v.tags.join(', ')}</span>{/if}</div>
                          <pre class="vbody">{v.body}</pre>
                        {:else}<p class="muted small">(pas de fiche)</p>{/if}
                      </div>
                    {/each}
                  </div>
                {:else}
                  {@render propChange(p)}
                {/if}
                {#if props.can_decide}
                  <div class="pact">
                    {#if p.conflict}
                      <button class="btn" disabled={busy} onclick={() => decideCard(p, 'replace')}><Icon name="check" size={15} /> Remplacer par la proposition</button>
                    {:else}
                      <button class="btn" disabled={busy} onclick={() => decideCard(p, 'accept')}><Icon name="check" size={15} /> {p.same ? 'Clore' : 'Accepter'}</button>
                    {/if}
                    <button class="btn danger" disabled={busy} onclick={() => decideCard(p, 'reject')}><Icon name="x" size={15} /> Refuser</button>
                  </div>
                {/if}
              </div>
            {/each}
          </div>
        {/each}
        {#each otherProps as p (p.branch)}
          <div class="prop">
            <div class="phead"><strong>{p.mine ? 'Votre proposition' : `Proposition de ${p.login}`}</strong>{#if p.card} <span class="tag">fiche <code>{p.card}</code></span>{/if}
              {#if !props.can_decide}<span class="tag">Votre proposition attend un admin</span>{/if}
            </div>
            <ul class="pfiles">
              {#each p.files as f}<li><span class="st st-{f.status}">{STATUS[f.status] ?? f.status}</span> <code>{f.path}</code></li>{/each}
            </ul>
            {#if p.log.length}<ul class="plog">{#each p.log as l}<li>{l.subject}</li>{/each}</ul>{/if}
            {#if p.diff}
              <div class="diff">
                <p class="legend"><span class="k add">Ajouté</span> <span class="k del">Retiré</span> <span class="k ctx">Inchangé, autour</span></p>
                {#each diffFiles(p.diff) as f (f.path)}
                  <div class="dfile"><div class="dpath">{f.path}</div>
                    {#each f.lines as l, i (i)}
                      {#if l.k === 'gap'}<div class="dl gap" aria-hidden="true">…</div>
                      {:else}<div class="dl {l.k}"><span class="sign" aria-label={l.k === 'add' ? 'ajouté' : l.k === 'del' ? 'retiré' : 'inchangé'}>{l.k === 'add' ? '+' : l.k === 'del' ? '−' : ''}</span><span class="dt">{l.t || ' '}</span></div>{/if}
                    {/each}
                  </div>
                {:else}
                  <pre class="raw">{p.diff}</pre>
                {/each}
              </div>
            {/if}
            {#if props.can_decide}
              <div class="pact">
                <button class="btn" disabled={busy} onclick={() => decide(p, true)}><Icon name="check" size={15} /> Accepter</button>
                <button class="btn danger" disabled={busy} onclick={() => decide(p, false)}><Icon name="x" size={15} /> Refuser</button>
              </div>
            {/if}
          </div>
        {/each}
      </section>
    {/if}

    {#if data && cards && !inCards && (scope === 'team' || data.files.length)}
      <section class="migr">
        {#if scope === 'team' && !data.can_undo}
          <p><strong>La mémoire de l'équipe est encore en fichiers.</strong> Un admin peut la passer en fiches : une chose retenue par fiche
            (faits, préférences, notes), triée et relue une par une. Rien ne change pour vous en attendant.</p>
        {:else if !preview}
          <p>
            <strong>{scope === 'team' ? 'La mémoire de l\'équipe est encore en fichiers.' : cards.migration?.undone ? 'Vous avez remis votre mémoire en fichiers.' : 'Votre mémoire est encore en fichiers.'}</strong>
            Elle peut passer en fiches : une chose retenue par fiche (faits, préférences, notes), triée et relue une par une. Le texte ne change pas,
            et l'on peut revenir aux fichiers.
          </p>
          <div class="pact"><button class="btn" disabled={busy} onclick={openPreview}><Icon name="layers" size={15} /> Voir l'aperçu du passage en fiches</button></div>
        {:else}
          <h2>Aperçu du passage en fiches</h2>
          <p class="muted">Rien n'est encore écrit. {preview.cards.length} fiche{preview.cards.length > 1 ? 's' : ''} :
            {previewGroups.map(([, label, l]) => `${l.length} ${(l.length > 1 ? label : KIND[l[0].kind]).toLowerCase()}`).join(', ')}.</p>
          {#if preview.blocked}<div class="fail blocked" role="alert"><Icon name="alert" size={15} /> <span>Pas encore : {preview.blocked}.</span></div>{/if}
          <div class="pgroups">
            {#each previewGroups as [k, label, list] (k)}
              <div class="group">{label} ({list.length})</div>
              {#each list as c (c.id)}
                <details class="pcard">
                  <summary><span class="ptitle">{c.title}</span> <code>{c.id}</code></summary>
                  {#if c.body}<div class="content"><Markdown text={c.body} /></div>{/if}
                </details>
              {/each}
            {/each}
          </div>
          {#if preview.removed.length}<p class="small"><strong>Retirés</strong> (leur texte est dans les fiches) : {#each preview.removed as p, i}{i ? ', ' : ''}<code>{p}</code>{/each}</p>{/if}
          {#if preview.kept.length}<p class="small"><strong>Gardés tels quels</strong> : {#each preview.kept as p, i}{i ? ', ' : ''}<code>{p}</code>{/each}</p>{/if}
          <div class="pact">
            <button class="btn" disabled={busy || !!preview.blocked} onclick={migrate}><Icon name="check" size={15} /> Passer en fiches</button>
            <button class="btn ghost" disabled={busy} onclick={() => (preview = null)}>Fermer l'aperçu</button>
          </div>
        {/if}
      </section>
    {/if}

    {#if !data && !error}
      <p class="muted">Chargement…</p>
    {:else if data && showCards}
      {#if importing === scope}
        <MemoryImport {scope} onclose={() => (importing = null)} ondone={imported} />
      {/if}
      <section class="cards" class:reading={!!card || !!editing} aria-label="Fiches">
        <div class="cbar">
          <div class="cnew">
            <input class="search" type="search" placeholder="Chercher dans les titres et les textes" aria-label="Chercher une fiche" bind:value={q} />
            <button class="btn newcard" disabled={busy} onclick={startNew}><Icon name="plus" size={15} /> Nouvelle fiche</button>
            {#if canImport && importing !== scope}<button class="btn ghost importer" disabled={busy} onclick={() => { notice = ''; importing = scope }}><Icon name="folder" size={15} /> Importer</button>{/if}
          </div>
          <div class="filters" role="group" aria-label="Genre">
            <button class="filter" class:on={!kindF} aria-pressed={!kindF} onclick={() => (kindF = '')}>Toutes ({all.length})</button>
            {#each KINDS as [k, label] (k)}
              {#if counts[k]}<button class="filter" class:on={kindF === k} aria-pressed={kindF === k} onclick={() => (kindF = kindF === k ? '' : k)}>{label} ({counts[k]})</button>{/if}
            {/each}
          </div>
          <div class="filters" role="group" aria-label="Filtres">
            <button class="filter" class:on={pinF} aria-pressed={pinF} onclick={() => (pinF = !pinF)}>Épinglées</button>
            {#if nBroken}<button class="filter warn" class:on={brokenF} aria-pressed={brokenF} onclick={() => (brokenF = !brokenF)}>À réparer ({nBroken})</button>{/if}
            {#if allTags.length}
              <select class="sel" aria-label="Étiquette" bind:value={tagF}>
                <option value="">Toutes les étiquettes</option>
                {#each allTags as t (t)}<option value={t}>{t}</option>{/each}
              </select>
            {/if}
            <select class="sel" aria-label="Tri" bind:value={sortAz}>
              <option value={false}>Récentes d'abord</option>
              <option value={true}>De A à Z</option>
            </select>
          </div>
        </div>

        {#if cards.budget}
          {@const b = cards.budget}
          <div class="gauge" class:full={b.titles.length}>
            <div class="gline"><span>Faits et préférences : <strong>{kio(b.used)}</strong> sur {kio(b.max)} dans le prompt{b.legacy ? ` (dont ${kio(b.legacy)} pour le context.md resté là)` : ''}</span></div>
            <div class="bar" role="meter" aria-label="Budget du prompt" aria-valuemin="0" aria-valuemax={b.max} aria-valuenow={b.used}><span style="width: {Math.min(100, (100 * b.used) / b.max)}%"></span></div>
            {#if b.titles.length}<p>{b.titles.length} fiche{b.titles.length > 1 ? 's' : ''} en « titre seulement » : l'assistant n'en voit que le titre et {b.titles.length > 1 ? 'les lit au besoin. Raccourcissez-les ou faites-en des notes.' : 'la lit au besoin. Raccourcissez-la ou faites-en une note.'}</p>{/if}
          </div>
        {/if}

        <div class="cpanes" class:reading={!!card || !!editing}>
          <div class="clist">
            {#each groupsShown as [k, label, list] (k)}
              <div class="group">{label}</div>
              {#each list as c (c.id)}
                <a class="ccard" class:on={c.id === cardSel} class:bad={c.broken} href={hrefCard(scope, c.id)}>
                  <span class="chead">
                    <span class="ctitle">{c.title}</span>
                    {#if c.pin}<span class="chip pin">épinglée</span>{/if}
                    {#if c.broken}<span class="chip bad">à réparer</span>{/if}
                    {#if titlesOnly.has(c.id)}<span class="chip">titre seulement</span>{/if}
                    {#if proposedIds.has(c.id)}<span class="chip warn">proposée</span>{/if}
                  </span>
                  {#if c.broken}<span class="cex">{c.broken}</span>{:else if excerpt(c)}<span class="cex">{excerpt(c)}</span>{/if}
                  {#if c.tags.length || when(c)}
                    <span class="cmeta">{#each c.tags as t (t)}<span class="tag">{t}</span>{/each}{#if when(c)}<span class="cdate">{when(c)}</span>{/if}</span>
                  {/if}
                </a>
              {/each}
            {:else}
              <p class="muted">{filtered ? 'Aucune fiche ne correspond.' : 'Aucune fiche encore.'}
                {#if filtered}<button class="link" onclick={clearFilters}>Tout montrer</button>{/if}</p>
            {/each}
            {#if cards.more}<p class="muted small">Et {cards.more} fiches de plus, non lues ici.</p>{/if}
          </div>

          <div class="reader">
            {#if editing && (!editing.id || card)}
              {@const sp = special(editing.kind)}
              {#if editing.id}<a class="back" href={hrefCard(scope, editing.id)} onclick={() => (editing = null)}><Icon name="chevron" size={14} /> La fiche</a>
              {:else}<button class="back link" onclick={() => (editing = null)}><Icon name="chevron" size={14} /> Toutes les fiches</button>{/if}
              <form class="editor" aria-label={editing.id ? 'Modifier la fiche' : 'Nouvelle fiche'} onsubmit={(ev) => { ev.preventDefault(); save() }}>
                <h2 class="rtitle">{editing.id ? (sp ? `Modifier « ${card.title} »` : 'Modifier la fiche') : 'Nouvelle fiche'}</h2>
                {#if editing.id && myProp}<p class="small pnote">Vous modifiez votre proposition (elle attend un admin), pas la fiche de l'équipe.</p>{/if}
                {#if sp}
                  <p class="small">{editing.kind === 'tache' ? 'Une tâche planifiée' : 'Un skill'} : seul son texte se change ici.
                    {#if editing.kind === 'tache'}Son planning et le reste : <a href={taskHref(editing.path)}>sur la page de la tâche</a>.{:else}Son nom et sa description : demandez-les à l'assistant.{/if}</p>
                {:else}
                  <label class="fld">Titre <input name="title" bind:value={editing.title} maxlength="100" required autocomplete="off" /></label>
                  <div class="frow">
                    <label class="fld">Genre
                      <select name="kind" bind:value={editing.kind}>{#each EDIT_KINDS as [k, label] (k)}<option value={k}>{label}</option>{/each}</select>
                    </label>
                    <label class="chk"><input type="checkbox" name="pin" bind:checked={editing.pin} /> Épinglée</label>
                  </div>
                  <p class="khint">{KIND_HINT[editing.kind]}</p>
                  <label class="fld">Étiquettes <input name="tags" bind:value={editing.tags} placeholder="séparées par des virgules" autocomplete="off" /></label>
                {/if}
                <div class="etabs" role="tablist" aria-label="Texte">
                  <button type="button" role="tab" aria-selected={!mdPreview} class:on={!mdPreview} onclick={() => (mdPreview = false)}>Texte</button>
                  <button type="button" role="tab" aria-selected={mdPreview} class:on={mdPreview} onclick={() => (mdPreview = true)}>Aperçu</button>
                </div>
                {#if mdPreview}
                  <div class="content epreview">{#if editing.body.trim()}<Markdown text={editing.body} />{:else}<p class="muted">Rien à montrer.</p>{/if}</div>
                {:else}
                  <textarea name="body" bind:value={editing.body} rows="12" aria-label="Texte de la fiche (Markdown)" placeholder={sp ? '' : 'Ce que l\'assistant doit retenir (Markdown).'}></textarea>
                {/if}
                <p class="khint">{editing.body.length} caractères{#if (editing.kind === 'fait' || editing.kind === 'preference') && editing.body.trim().length > 600} : au-delà de 600 conseillés pour un {editing.kind === 'fait' ? 'fait' : 'une préférence'}, gardez un résumé et mettez le détail dans une note{/if}.</p>
                <div class="pact">
                  <button class="btn" type="submit" disabled={busy}><Icon name="check" size={15} /> {proposeOnly ? 'Proposer' : 'Enregistrer'}</button>
                  <button class="btn ghost" type="button" disabled={busy} onclick={() => (editing = null)}>Annuler</button>
                </div>
                {#if proposeOnly}<p class="khint">Un admin de l'équipe accepte votre proposition avant qu'elle s'applique.</p>{/if}
              </form>
            {:else if card}
              <a class="back" href={hrefCard(scope)}><Icon name="chevron" size={14} /> Toutes les fiches</a>
              <h2 class="rtitle">{card.title}</h2>
              <div class="rchips">
                <span class="chip kind">{KIND[card.kind] ?? card.kind}</span>
                {#if card.pin}<span class="chip pin">épinglée</span>{/if}
                {#if titlesOnly.has(card.id)}<span class="chip">titre seulement dans le prompt</span>{/if}
                {#if proposedIds.has(card.id) && !myProp}<span class="chip warn">proposée</span>{/if}
              </div>
              <div class="ract">
                <button class="btn sm edit" disabled={busy || cardText == null} onclick={startEdit}><Icon name="pencil" size={14} /> {myProp ? 'Modifier ma proposition' : 'Modifier'}</button>
                <button class="btn ghost sm del" disabled={busy} onclick={removeCard}>{proposeOnly ? 'Proposer la suppression' : 'Supprimer'}</button>
              </div>
              {#if myProp}
                <div class="mine" role="status">
                  <p><strong>Votre proposition attend un admin.</strong> Ce que vous proposez de changer :</p>
                  {@render propChange(myProp)}
                </div>
              {/if}
              {#if card.broken}<div class="fail"><Icon name="alert" size={15} /> <span>À réparer : {card.broken}. Son texte est montré tel quel ; l'assistant la voit comme une note.</span></div>{/if}
              <dl class="box rfields">
                {#if card.tags.length}<dt>Étiquettes</dt><dd>{card.tags.join(', ')}</dd>{/if}
                {#if card.source}<dt>D'où</dt><dd>{SOURCE[card.source] ?? card.source}{#if card.thread}{' · '}<a href="{base}/t/{card.thread}">la conversation</a>{:else if card.other_thread}{' · la conversation d\'un membre'}{/if}</dd>{/if}
                {#if card.created}<dt>Créée</dt><dd>{card.created}</dd>{/if}
                {#if card.updated}<dt>Modifiée</dt><dd>{card.updated}</dd>{/if}
                {#if cardLog[0]}<dt>Dernier changement</dt><dd>{cardLog[0].date} · {cardLog[0].author}</dd>{/if}
                <dt>Fichier</dt><dd><code>{card.path}</code></dd>
              </dl>
              {#if card.kind === 'tache'}<p class="small"><a href="{base}/activite/tache?scope={scope}&path={encodeURIComponent(card.path)}">Ouvrir la tâche</a> (ses instructions, ses passages).</p>{/if}
              {#if cardErr}<div class="fail"><Icon name="alert" size={15} /> {cardErr}</div>{/if}
              {#if cardText != null}
                {#if card.broken}<pre class="content raw">{cardText}</pre>
                {:else}<div class="content rbody"><Markdown text={bodyOf(cardText)} /></div>{/if}
              {/if}

              <h3>Historique de la fiche</h3>
              <ol class="log">
                {#each cardLog as e, i (e.commit)}
                  <li class:undone={e.undone}>
                    <div class="line"><span class="date">{e.date}</span> · <span class="author">{e.author}</span> · <span class="subj">{e.subject}</span></div>
                    <div class="meta">
                      <code title={e.commit}>{e.short}</code>
                      {#if e.thread}<a href="{base}/t/{e.thread}">conversation</a>{:else if e.other_thread}<span class="tag">depuis la conversation d'un membre</span>{/if}
                      {#if e.task}<span class="tag">tâche de fond</span>{/if}
                      {#if i === 0}<span class="tag">version actuelle</span>{/if}
                      <button class="btn ghost sm" onclick={() => viewVersion(e)}>{oldVer?.commit === e.commit ? 'Masquer' : 'Voir cette version'}</button>
                      {#if i > 0}<button class="btn ghost sm restore" disabled={busy} onclick={() => restore(e)}>{proposeOnly ? 'Proposer cette version' : 'Revenir à cette version'}</button>{/if}
                    </div>
                    {#if oldVer?.commit === e.commit}
                      {#if oldVer.error}<p class="muted small">{oldVer.error}</p>
                      {:else}<pre class="content raw old">{oldVer.text}</pre>{/if}
                    {/if}
                  </li>
                {:else}
                  <li class="none">Aucun changement.</li>
                {/each}
              </ol>
            {:else}
              <p class="hint">Choisissez une fiche pour la lire, avec son historique.</p>
            {/if}
          </div>
        </div>

        <div class="cfoot">
          {#if cards.legacy.length}<p class="small">Restent en fichiers : {#each cards.legacy as p, i}{i ? ', ' : ''}<code>{p}</code>{/each}{cards.budget?.legacy ? ' (le context.md compte dans le budget du prompt)' : ''}.</p>{/if}
          <div class="pact">
            <a class="btn ghost sm" href={hrefFiles(scope)}><Icon name="folder" size={14} /> Fichiers de la mémoire</a>
            {#if data.can_undo}<button class="btn danger sm" disabled={busy} onclick={unmigrate}>Revenir aux fichiers</button>{/if}
          </div>
        </div>
      </section>
    {:else if data}
      {#if inCards}<p class="small"><a href={hrefCard(scope)}>← Les fiches</a> · Les fichiers de la mémoire (réglages, pièces jointes, autres fichiers).</p>{/if}
      <div class="panes">
        <nav class="files" aria-label="Fichiers">
          <a class="all" class:on={!sel} href={href(scope)}><Icon name="reset" size={15} /> Tous les changements</a>
          {#each groups as [label, list]}
            <div class="group">{label}</div>
            {#each list as f (f.path)}
              <a class:on={sel === f.path} href={href(scope, f.path)} title={f.title ?? f.path}>
                <span class="fname">{f.label ?? f.path}</span>{#if f.size != null}<span class="fsize">{size(f.size)}</span>{/if}
              </a>
            {/each}
          {:else}
            <p class="muted">{scope === 'me' ? 'Rien encore : l\'assistant y range ce qu\'il retient de vous.' : 'Rien encore dans la mémoire de l\'équipe.'}</p>
          {/each}
        </nav>

        <div class="view">
          <h2 class="path">{sel || 'Tous les changements'}</h2>
          {#if fileError}<div class="fail"><Icon name="alert" size={15} /> {fileError}</div>{/if}
          {#if sel === PERMISSIONS}
            <p class="box">Ce qui demande une confirmation dans la conversation. Les confirmations se règlent sur la page <a href="{base}/confirmations">Confirmations</a> (un admin les change).</p>
          {:else if file}
            {#if sel === SETTINGS && settings}
              <dl class="box">
                <dt>Nom</dt><dd>{settings.name || '(par défaut)'}</dd>
                <dt>Ton de la marque</dt><dd>{settings.brand_tone || '(par défaut : professionnel et chaleureux)'}</dd>
                <dt>Idées d'amélioration</dt><dd>{settings.improvements ? 'activées' : 'désactivées'}</dd>
              </dl>
            {/if}
            {#if md}
              <div class="content"><Markdown text={file.content} /></div>
            {:else}
              <pre class="content raw">{file.content}</pre>
            {/if}
          {/if}

          {#if sel && isCommon(sel)}
            <p class="muted small">Skill commun à toutes les équipes, livré avec wagudesk : en lecture seule, sans historique ici.</p>
          {:else}
            <h3>Historique</h3>
            <ol class="log">
              {#each entries as e (e.commit)}
                <li class:undone={e.undone}>
                  <div class="line"><span class="date">{e.date}</span> · <span class="author">{e.author}</span> · <span class="subj">{e.subject}</span></div>
                  <div class="meta">
                    <code title={e.commit}>{e.short}</code>
                    {#if e.thread}<a href="{base}/t/{e.thread}">conversation</a>{:else if e.other_thread}<span class="tag">depuis la conversation d'un membre</span>{/if}
                    {#if e.task}<span class="tag">tâche de fond</span>{/if}
                    {#if e.undone}<span class="tag">annulé</span>{/if}
                    {#if data.can_undo && !e.undone && !e.reverts}
                      <button class="btn ghost sm" disabled={busy} onclick={() => undo(e)}>{scope === 'me' ? 'Oublier' : 'Annuler ce changement'}</button>
                    {/if}
                  </div>
                </li>
              {:else}
                <li class="none">Aucun changement.</li>
              {/each}
            </ol>
          {/if}
        </div>
      </div>
    {/if}
  </div>
</div>

<style>
  .page { flex: 1; overflow-y: auto; }
  .col { max-width: 980px; margin: 0 auto; padding: 28px 20px 40px; }
  h1 { display: flex; align-items: center; gap: 10px; font: 600 24px var(--title); margin: 0 0 6px; }
  h2 { font: 600 16px var(--title); margin: 0 0 8px; }
  h3 { font: 600 14px var(--title); margin: 18px 0 8px; color: var(--muted); }
  .lead { color: var(--muted); margin: 0 0 18px; }
  .muted { color: var(--faint); font-size: 13.5px; margin: 0 0 10px; }
  .small { font-size: 12.5px; margin-top: 12px; }
  .tabs { display: flex; gap: 4px; border-bottom: 1px solid var(--line); margin-bottom: 16px; }
  .tabs a { padding: 8px 14px; color: var(--muted); text-decoration: none; font-size: 14px; border-bottom: 2px solid transparent; margin-bottom: -1px; }
  .tabs a.on { color: var(--accent-text); border-bottom-color: var(--accent); font-weight: 550; }
  .fail, .done { display: flex; align-items: center; gap: 8px; padding: 9px 12px; border-radius: 10px; font-size: 14px; margin-bottom: 14px; }
  .fail { background: var(--danger-soft); color: var(--danger); }
  .done { background: var(--ok-soft); color: var(--ok); }
  .passed { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; padding: 10px 12px; border: 1px solid var(--line); border-radius: 12px; background: var(--accent-soft); color: var(--ink); font-size: 14px; margin-bottom: 14px; }
  .passed p { flex: 1; min-width: 220px; margin: 0; }
  .passed .pact { margin: 0; }
  .passed .btn.sm { margin-left: 0; }
  .panes { display: grid; grid-template-columns: 260px minmax(0, 1fr); gap: 18px; align-items: start; }
  .files { display: flex; flex-direction: column; border: 1px solid var(--line); border-radius: 12px; background: var(--surface); padding: 6px; }
  .files a { display: flex; align-items: center; gap: 8px; padding: 6px 8px; border-radius: 8px; color: var(--ink); text-decoration: none; font-size: 13px; }
  .files a:hover { background: var(--sand-2); }
  .files a.on { background: var(--accent-soft); color: var(--accent-text); }
  .files .all { font-weight: 550; }
  .fname { flex: 1; min-width: 0; overflow-wrap: anywhere; }
  .fsize { color: var(--faint); font-size: 11.5px; flex: none; }
  .group { font-size: 10.5px; font-weight: 600; text-transform: uppercase; letter-spacing: .09em; color: var(--faint); padding: 12px 8px 4px; }
  .view { min-width: 0; }
  .path { font: 600 15px var(--mono); overflow-wrap: anywhere; }
  .box { border: 1px solid var(--line); border-radius: 12px; background: var(--surface); padding: 12px 14px; font-size: 14px; margin: 0 0 12px; }
  dl.box { display: grid; grid-template-columns: max-content 1fr; gap: 6px 14px; }
  dt { color: var(--faint); }
  dd { margin: 0; }
  .content { border: 1px solid var(--line); border-radius: 12px; background: var(--surface); padding: 4px 16px; font-size: 14px; overflow-wrap: anywhere; }
  .raw { padding: 12px 14px; font: 12.5px/1.5 var(--mono); white-space: pre-wrap; margin: 0; }
  .log { list-style: none; padding: 0; margin: 0; border: 1px solid var(--line); border-radius: 12px; background: var(--surface); }
  .log li { padding: 9px 12px; border-top: 1px solid var(--line); font-size: 13.5px; }
  .log li:first-child { border-top: 0; }
  .log li.undone .subj { text-decoration: line-through; color: var(--faint); }
  .log li.none { color: var(--faint); }
  .date { color: var(--muted); font-variant-numeric: tabular-nums; }
  .author { font-weight: 550; }
  .meta { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 10px; margin-top: 4px; font-size: 12.5px; }
  .meta code { font: 12px var(--mono); color: var(--faint); }
  .meta a { color: var(--accent-text); }
  .tag { font-size: 12px; color: var(--faint); background: var(--sand); border-radius: 6px; padding: 1px 6px; }
  .btn.sm { height: 28px; padding: 0 10px; font-size: 12.5px; margin-left: auto; }
  .props { margin-bottom: 22px; }
  .prop { border: 1px solid var(--line); border-radius: 12px; background: var(--surface); padding: 12px 14px; margin-bottom: 10px; font-size: 14px; }
  .phead { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  .pfiles, .plog { list-style: none; padding: 0; margin: 8px 0 0; }
  .pfiles code { font: 12.5px var(--mono); overflow-wrap: anywhere; }
  .plog li { color: var(--muted); font-size: 13px; }
  .plog li::before { content: '· '; }
  .st { font-size: 12px; border-radius: 6px; padding: 1px 6px; background: var(--sand); color: var(--muted); }
  .st-A { background: var(--ok-soft); color: var(--ok); }
  .st-D { background: var(--danger-soft); color: var(--danger); }
  .diff { margin: 10px 0 0; display: grid; gap: 10px; max-height: 480px; overflow: auto; }
  .legend { margin: 0; display: flex; gap: 8px; flex-wrap: wrap; font-size: 12px; }
  .k { padding: 1px 8px; border-radius: 6px; }
  .k.add, .dl.add { background: var(--ok-soft); color: var(--ok); }
  .k.del, .dl.del { background: var(--danger-soft); color: var(--danger); }
  .k.ctx { background: var(--sand); color: var(--muted); }
  .dfile { border: 1px solid var(--line); border-radius: 10px; overflow: hidden; }
  .dpath { padding: 6px 10px; font: 12px var(--mono); color: var(--muted); border-bottom: 1px solid var(--line); background: var(--surface); }
  .dl { display: grid; grid-template-columns: 22px 1fr; font-size: 14px; line-height: 1.5; }
  .dl.ctx { color: var(--muted); }
  .dl.gap { display: block; padding: 0 10px; color: var(--faint); }
  .sign { text-align: center; font-weight: 700; }
  .dt { padding-right: 10px; white-space: pre-wrap; overflow-wrap: anywhere; min-width: 0; }
  .raw { margin: 0; font: 12px/1.5 var(--mono); white-space: pre-wrap; }
  .pact { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 12px; }
  /* The migration's offer and preview. */
  .migr { border: 1px solid var(--line); border-radius: 12px; background: var(--surface); padding: 12px 14px; margin-bottom: 18px; font-size: 14px; }
  .migr p { margin: 0 0 6px; }
  .migr .pact { margin-top: 10px; }
  .migr code { font: 12px var(--mono); overflow-wrap: anywhere; }
  .blocked { margin: 8px 0; }
  .pgroups { max-height: 420px; overflow: auto; border: 1px solid var(--line); border-radius: 10px; padding: 0 8px 8px; margin: 8px 0; }
  .pcard summary { cursor: pointer; padding: 5px 4px; font-size: 13.5px; overflow-wrap: anywhere; }
  .pcard summary code { color: var(--faint); font-size: 11.5px; }
  .pcard .content { margin: 0 0 6px; }
  /* The cards. */
  .cbar { display: grid; gap: 8px; margin-bottom: 12px; }
  .search { width: 100%; box-sizing: border-box; height: 38px; padding: 0 12px; border: 1px solid var(--line); border-radius: 10px; background: var(--surface); color: var(--ink); font: inherit; font-size: 14px; }
  .filters { display: flex; gap: 6px; flex-wrap: wrap; align-items: center; }
  .filter { border: 1px solid var(--line); background: var(--surface); color: var(--muted); border-radius: 999px; padding: 3px 11px; font: inherit; font-size: 13px; cursor: pointer; }
  .filter.on { background: var(--accent-soft); color: var(--accent-text); border-color: color-mix(in srgb, var(--accent) 45%, var(--line)); }
  .filter.warn.on { background: var(--warn-soft); color: var(--warn); border-color: color-mix(in srgb, var(--warn) 45%, var(--line)); }
  .sel { height: 28px; border: 1px solid var(--line); border-radius: 999px; background: var(--surface); color: var(--muted); font: inherit; font-size: 13px; padding: 0 8px; max-width: 100%; }
  .gauge { border: 1px solid var(--line); border-radius: 12px; background: var(--surface); padding: 10px 12px; margin-bottom: 14px; font-size: 13.5px; color: var(--muted); }
  .gauge strong { color: var(--ink); }
  .gauge p { margin: 6px 0 0; color: var(--warn); font-size: 13px; }
  .bar { height: 6px; border-radius: 999px; background: var(--sand); overflow: hidden; margin-top: 6px; }
  .bar span { display: block; height: 100%; background: var(--accent); border-radius: 999px; }
  .gauge.full .bar span { background: var(--warn); }
  .cpanes { display: grid; grid-template-columns: minmax(0, 360px) minmax(0, 1fr); gap: 18px; align-items: start; }
  .clist { display: flex; flex-direction: column; gap: 6px; min-width: 0; }
  .clist .group { padding: 8px 2px 0; }
  .ccard { display: flex; flex-direction: column; gap: 4px; padding: 9px 11px; border: 1px solid var(--line); border-radius: 11px; background: var(--surface); color: var(--ink); text-decoration: none; font-size: 13.5px; min-width: 0; }
  .ccard:hover { border-color: color-mix(in srgb, var(--accent) 35%, var(--line)); }
  .ccard.on { background: var(--accent-soft); border-color: color-mix(in srgb, var(--accent) 45%, var(--line)); }
  .ccard.bad { border-color: color-mix(in srgb, var(--danger) 45%, var(--line)); }
  .chead { display: flex; flex-wrap: wrap; align-items: center; gap: 4px 6px; }
  .ctitle { font-weight: 600; flex: 1 1 auto; min-width: 0; overflow-wrap: anywhere; }
  .cex { color: var(--muted); font-size: 12.5px; overflow-wrap: anywhere; display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
  .cmeta { display: flex; flex-wrap: wrap; gap: 4px 6px; align-items: center; font-size: 12px; }
  .cdate { color: var(--faint); margin-left: auto; font-variant-numeric: tabular-nums; }
  .chip { flex: none; font-size: 11.5px; font-weight: 600; padding: 1px 7px; border-radius: 999px; background: var(--sand); color: var(--muted); }
  .chip.pin, .chip.kind { background: var(--accent-soft); color: var(--accent-text); }
  .chip.bad { background: var(--danger-soft); color: var(--danger); }
  .reader { min-width: 0; }
  .back { display: none; align-items: center; gap: 4px; color: var(--accent-text); font-size: 13.5px; text-decoration: none; margin-bottom: 8px; }
  .back :global(svg) { transform: rotate(180deg); }
  .rtitle { font: 600 19px var(--title); margin: 0 0 6px; overflow-wrap: anywhere; }
  .rchips { display: flex; flex-wrap: wrap; gap: 6px; margin-bottom: 10px; }
  .rfields { font-size: 13.5px; }
  .rfields code { font: 12px var(--mono); overflow-wrap: anywhere; }
  .rfields dd { min-width: 0; overflow-wrap: anywhere; }
  .rbody { margin-bottom: 4px; }
  .old { margin-top: 8px; max-height: 320px; overflow: auto; }
  .hint { color: var(--faint); font-size: 14px; border: 1px dashed var(--line); border-radius: 12px; padding: 22px 16px; text-align: center; margin: 0; }
  .cfoot { margin-top: 22px; border-top: 1px solid var(--line); padding-top: 10px; }
  .cfoot .btn.sm { margin-left: 0; }
  .cfoot code { font: 12px var(--mono); }
  .link { border: 0; background: none; color: var(--accent-text); font: inherit; cursor: pointer; padding: 0; text-decoration: underline; }
  /* The editor (lot 5). */
  .cnew { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; }
  .cnew .search { flex: 1 1 220px; min-width: 0; }
  .newcard { flex: none; height: 38px; white-space: nowrap; }
  .ract { display: flex; flex-wrap: wrap; gap: 8px; margin: 0 0 12px; }
  .ract .btn.sm { margin-left: 0; }
  .editor { display: grid; gap: 10px; border: 1px solid var(--line); border-radius: 12px; background: var(--surface); padding: 14px; }
  .editor .rtitle { margin: 0; }
  .editor .small { margin: 0; }
  .fld { display: grid; gap: 4px; font-size: 13px; color: var(--muted); }
  .fld input, .fld select { height: 36px; box-sizing: border-box; width: 100%; padding: 0 10px; border: 1px solid var(--line); border-radius: 8px; background: var(--paper); color: var(--ink); font: inherit; font-size: 14px; }
  .frow { display: flex; flex-wrap: wrap; gap: 10px 16px; align-items: end; }
  .frow .fld { flex: 1 1 160px; }
  .chk { display: inline-flex; align-items: center; gap: 6px; font-size: 14px; height: 36px; }
  .khint { margin: 0; font-size: 12.5px; color: var(--faint); }
  .editor textarea { width: 100%; box-sizing: border-box; min-height: 220px; font: 13.5px/1.55 var(--mono); padding: 10px 12px; border: 1px solid var(--line); border-radius: 8px; background: var(--paper); color: var(--ink); resize: vertical; }
  .epreview { min-height: 120px; }
  .etabs { display: flex; gap: 4px; border-bottom: 1px solid var(--line); }
  .etabs button { border: 0; background: none; padding: 6px 12px; font: inherit; font-size: 13px; color: var(--muted); border-bottom: 2px solid transparent; margin-bottom: -1px; cursor: pointer; }
  .etabs button.on { color: var(--accent-text); border-bottom-color: var(--accent); font-weight: 550; }
  .editor .pact { margin-top: 2px; }
  .pnote { color: var(--warn); }
  .mine { border: 1px solid color-mix(in srgb, var(--warn) 40%, var(--line)); background: var(--warn-soft); border-radius: 12px; padding: 10px 12px; margin-bottom: 12px; font-size: 13.5px; }
  .mine > p { margin: 0 0 6px; }
  .chip.warn { background: var(--warn-soft); color: var(--warn); }
  .chip.add { background: var(--ok-soft); color: var(--ok); }
  /* The card proposals. */
  .pmember { border: 1px solid var(--line); border-radius: 12px; padding: 10px 12px 2px; margin-bottom: 12px; }
  .pmhead { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 8px; margin-bottom: 10px; font-size: 14px; }
  .pmall { display: flex; gap: 6px; margin-left: auto; }
  .pmall .btn.sm { margin-left: 0; }
  .cprop.conflict { border-color: color-mix(in srgb, var(--warn) 50%, var(--line)); }
  .ptitle2 { overflow-wrap: anywhere; }
  .pfields { margin: 8px 0 6px; color: var(--muted); }
  .pbody { max-height: 320px; overflow: auto; }
  .frows { display: grid; grid-template-columns: max-content minmax(0, 1fr); gap: 4px 12px; margin: 10px 0 0; font-size: 13.5px; }
  .frows dd { overflow-wrap: anywhere; }
  .from { text-decoration: line-through; color: var(--danger); }
  .to { color: var(--ok); font-weight: 550; }
  .three { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 8px; margin-top: 8px; }
  .ver { border: 1px solid var(--line); border-radius: 10px; padding: 8px 10px; min-width: 0; background: var(--paper); }
  .ver:last-child { border-color: color-mix(in srgb, var(--accent) 45%, var(--line)); }
  .vlabel { font-size: 10.5px; font-weight: 600; text-transform: uppercase; letter-spacing: .08em; color: var(--faint); margin-bottom: 4px; }
  .vtitle { font-weight: 600; font-size: 13.5px; overflow-wrap: anywhere; margin-bottom: 4px; }
  .vbody { margin: 0; font: 12.5px/1.5 var(--mono); white-space: pre-wrap; overflow-wrap: anywhere; max-height: 260px; overflow: auto; }
  .report { border: 1px solid var(--line); border-radius: 12px; background: var(--surface); padding: 10px 12px; margin-bottom: 14px; font-size: 13.5px; }
  .report ul { list-style: none; padding: 0; margin: 6px 0 8px; display: grid; gap: 3px; }
  .report li { display: flex; gap: 6px; align-items: baseline; color: var(--ok); }
  .report li.ko { color: var(--warn); }
  .report .btn.sm { margin-left: 0; }
  @media (max-width: 860px) {
    .three { grid-template-columns: minmax(0, 1fr); }
    .panes { grid-template-columns: 1fr; }
    .col { padding: 18px 12px 32px; }
    .cpanes { grid-template-columns: minmax(0, 1fr); }
    .cpanes.reading .clist, .cpanes:not(.reading) .reader, .cards.reading .cbar, .cards.reading .gauge { display: none; }
    .back { display: inline-flex; }
  }
</style>
