import { ClipboardList, Dumbbell, History, ScrollText, Shield, Trophy } from 'lucide-react'
import { useLoad } from '../useLoad'
import { useEffect, useMemo, useRef, useState } from 'react'
import { api } from '../api'
import type { ClubListItem } from '../bindings/ClubListItem'
import type { ClubProfile } from '../bindings/ClubProfile'
import type { ClubTactics } from '../bindings/ClubTactics'
import type { Fixture } from '../bindings/Fixture'
import type { ReserveLineup } from '../bindings/ReserveLineup'
import type { SquadAttributes } from '../bindings/SquadAttributes'
import type { SquadMore } from '../bindings/SquadMore'
import type { SquadPlayer } from '../bindings/SquadPlayer'
import CascadeMenu, { type MenuNode } from '../components/CascadeMenu'
import { ClubFixtureList, MatchInfo } from '../components/Fixtures'
import SquadTable from '../components/SquadTable'
import { headerColumn } from '../squadColumns'
import TransfersPanel from '../components/TransfersPanel'
import { BottomBar, Empty, ErrorBox, PurpleMenu, ScreenHeader, Tabs, type MenuOption } from '../components/Screen'
import { shortListName } from '../format'
import { useGame } from '../game'
import { useNav, useScreenState } from '../nav'
import { BENCH, selectionOf, spotOf, swap, useDragSwap } from '../selection'
import {
  FILTER_OPTIONS,
  loadFilter,
  loadView,
  saveFilter,
  saveView,
  VIEW_TITLE,
  ATTRIBUTE_GROUPS,
  MORE_COMPETITIONS,
  formAverage,
  moraleRank,
  sortByColumn,
  sortLabel,
  type AttributeGroup,
  type HeaderSort,
  passes,
  squadName,
  type Filter,
} from '../squad'
import { TABS, VIEWS, CRITERIA, criterionLabel, shortRole, byNullsLast } from './club/squadView'
import type { View, Criterion, Entry } from './club/squadView'
import { SquadGrid } from './club/SquadGrid'
import { Info } from './club/ClubInfo'
import { FriendlyActions, InviteButton } from './club/FriendlyButtons'

// A última ficha de cada clube (por jogo aberto): reabrir o elenco mostra-a logo e o pedido novo a substitui
const clubCache = new Map<string, ClubProfile>()

export default function ClubPage({ id, reserves, initialTab }: { id: number; reserves?: boolean; initialTab?: string }) {
  const nav = useNav()
  const game = useGame()
  const cacheKey = `${game.info?.name ?? ''}:${id}`
  const [club, setClubState] = useState<ClubProfile | null>(() => clubCache.get(cacheKey) ?? null)
  const setClub = (c: ClubProfile) => {
    clubCache.set(cacheKey, c)
    setClubState(c)
  }
  // Outro clube na mesma página: o que houver na memória até chegar a resposta
  const [shownKey, setShownKey] = useState(cacheKey)
  if (shownKey !== cacheKey) {
    setShownKey(cacheKey)
    setClubState(clubCache.get(cacheKey) ?? null)
  }
  const [fixtures, setFixtures] = useState<Fixture[]>([])
  const [error, setError] = useState<string | null>(null)
  const [tab, setTab] = useScreenState('tab', initialTab ?? 'squad')
  const [view, setView] = useState<View>(() =>
    loadView(
      VIEWS.flatMap((o) => (o === 'separator' ? [] : [o.key])),
      'traditional',
    ),
  )
  const [filter, setFilterState] = useState<Filter>(loadFilter)
  const setFilter = (update: (f: Filter) => Filter) =>
    setFilterState((f) => {
      const next = update(f)
      saveFilter(next)
      return next
    })
  const [criterion, setCriterion] = useScreenState<Criterion>('criterion', 'position')
  const [headerSort, setHeaderSort] = useScreenState<HeaderSort | null>('headerSort', null)
  // Mais Dados (por competição) e Atributos (por grupo): o que vem do core para essas vistas
  const [moreKind, setMoreKind] = useScreenState('moreKind', '')
  const [group, setGroup] = useScreenState<AttributeGroup>('group', 'physical')
  const [more, setMore] = useState<Map<number, SquadMore>>(new Map())
  const [attributes, setAttributes] = useState<Map<number, SquadAttributes['attributes']>>(new Map())
  const [selected, setSelected] = useScreenState('selected', 0)
  const [tactics, setTactics] = useState<ClubTactics | null>(null)
  const gridRef = useRef<HTMLDivElement>(null)
  const mine = game.mode === 'game' && game.info?.club.id === id
  // O menu do clube (▸ na faixa) e os clubes da divisão, pedidos ao abri-lo
  const [clubMenu, setClubMenu] = useState<{ x: number; y: number } | null>(null)
  const [divisionClubs, setDivisionClubs] = useState<ClubListItem[] | null>(null)

  useLoad(() => api.getClub(id), [id], setClub, setError)

  // Jogos do clube e a tabela da competição, recarregados a cada dia do jogo
  const date = game.info?.date
  // O jogo escolhido no Calendário (para cancelar um amigável); `reload` volta a pedir a lista
  const [picked, setPicked] = useState<Fixture | null>(null)
  const [reload, setReload] = useState(0)
  useEffect(() => {
    if (!date) return
    api.clubFixtures(id).then(
      (fs) => {
        setFixtures(fs)
      },
      () => {},
    )
  }, [id, date, reload])
  // Nas reservas do treinador, o onze do próximo jogo delas: clicar no número ou na casa põe
  // ou tira da equipa (o adjunto completa o resto)
  const [reserveLineup, setReserveLineup] = useState<ReserveLineup | null>(null)
  useEffect(() => {
    if (!date || !reserves || !mine) return
    api.reserveLineup().then(setReserveLineup, () => setReserveLineup(null))
  }, [date, reserves, mine])
  const setPicks = async (picks: number[]) => {
    try {
      setReserveLineup(await api.setReservePicks(picks))
      setError(null)
    } catch (err) {
      setError(String(err))
    }
  }
  const toggleReserve = (e: Entry) => {
    const picks = reserveLineup?.picks ?? []
    void setPicks(picks.includes(e.id) ? picks.filter((p) => p !== e.id) : [...picks, e.id])
  }
  // Nas reservas, o Calendário é o dos jogos delas (dois dias antes de cada jogo do campeonato)
  const [reserveFixtures, setReserveFixtures] = useState<Fixture[]>([])
  useEffect(() => {
    if (!date || !reserves) return
    api.reserveFixtures(id).then(setReserveFixtures, () => setReserveFixtures([]))
  }, [id, date, reserves])
  // No clube do treinador, a escolha da equipa (para as casas GR, DD... SB1 do plantel)
  useEffect(() => {
    if (mine) api.getClubTactics(id).then(setTactics, () => {})
  }, [id, mine, date])

  const drag = useDragSwap({
    enabled: mine && !!tactics,
    onClick: () => {},
    onDrop: async (from, to) => {
      if (!tactics) return
      try {
        setTactics(await api.setTactics(swap(selectionOf(tactics), from, to)))
        const info = await api.gameInfo()
        if (info) game.update(info)
      } catch (e) {
        setError(String(e))
      }
    },
  })

  // "Limpar Equipa", como no CM: tira todos da equipa (antes do jogo o adjunto preenche o que ficar vazio)
  const clearTeam = async () => {
    if (!tactics) return
    try {
      const sel = selectionOf(tactics)
      setTactics(
        await api.setTactics({
          ...sel,
          auto: false,
          starters: sel.starters.map(() => null),
          bench: [],
        }),
      )
      const info = await api.gameInfo()
      if (info) game.update(info)
      setError(null)
    } catch (err) {
      setError(String(err))
    }
  }

  const toggle = async (e: Entry) => {
    if (!tactics) return
    try {
      const next = await api.togglePlayer(selectionOf(tactics), e.id)
      setTactics(await api.setTactics(selectionOf(next)))
      const info = await api.gameInfo()
      if (info) game.update(info)
      setError(null)
    } catch (err) {
      setError(String(err))
    }
  }

  const nextMatch = fixtures.find((f) => f.homeGoals === null)
  const lastMatch = fixtures.filter((f) => f.homeGoals !== null).at(-1)

  // Ordenar ao clicar num cabeçalho, como no CM (a seta diz o sentido)
  const columnOf = (label: string) => headerColumn(view, { more, attributes, group }, label)
  const clickHeader = (label: string) => {
    if (!columnOf(label)?.sort) return
    setHeaderSort((s) => ({ label, reverse: s?.label === label && !s.reverse }))
    setSelected(0)
  }
  const headerText = (label: string) => sortLabel(label, headerSort, columnOf(label))

  // Os jogadores da vista: plantel principal ou reservas (com os séniores, se pedido), filtrados e ordenados
  const players: SquadPlayer[] = useMemo(() => {
    if (!club) return []
    const list = club.players.filter((p) => (reserves ? p.reserve || filter.seniors : !p.reserve || filter.reserves) && passes(p, filter))
    const name = (a: { listName: string }, b: { listName: string }) => a.listName.localeCompare(b.listName)
    // Do maior para o menor nos números do jogo; os sem valor no fim
    const desc = (f: (p: SquadPlayer) => number | null | undefined) => (a: SquadPlayer, b: SquadPlayer) =>
      byNullsLast(f(b) ?? null, f(a) ?? null) || name(a, b)
    const asc = (f: (p: SquadPlayer) => number | string | null | undefined) => (a: SquadPlayer, b: SquadPlayer) => {
      const x = f(a) ?? null
      const y = f(b) ?? null
      if (x === null || y === null) return x === y ? name(a, b) : x === null ? 1 : -1
      return (typeof x === 'string' ? x.localeCompare(String(y)) : x - Number(y)) || name(a, b)
    }
    const sorters: Record<Criterion, (a: SquadPlayer, b: SquadPlayer) => number> = {
      name,
      position: (a, b) => a.positionOrder - b.positionOrder || name(a, b),
      number: asc((p) => p.squadNumber),
      form: desc(formAverage),
      morale: asc(moraleRank),
      condition: desc((p) => p.condition),
      nation: asc((p) => p.nation),
      age: asc((p) => p.age),
      caps: desc((p) => p.caps),
      intlGoals: desc((p) => p.intlGoals),
      wage: desc((p) => p.wage),
      contract: asc((p) => p.contractExpires),
      value: desc((p) => p.value),
      goals: desc((p) => p.goals),
      conceded: desc((p) => more.get(p.id)?.conceded),
      assists: desc((p) => p.assists),
      rating: desc((p) => p.rating),
    }
    list.sort(sorters[criterion])
    if (view === 'penalties') list.sort((a, b) => byNullsLast(a.penaltyOrder, b.penaltyOrder))
    // Por cima do Critério, o cabeçalho clicado (outra vez: ao contrário)
    const col = headerSort && headerColumn(view, { more, attributes, group }, headerSort.label)
    if (col) sortByColumn(list, col, headerSort.reverse)
    return list
  }, [club, reserves, filter, criterion, view, more, attributes, group, headerSort])

  const needMore = view === 'more' || criterion === 'conceded'
  useEffect(() => {
    if (!needMore || game.mode !== 'game') return
    api.squadMore(id, moreKind).then(
      (rows) => setMore(new Map(rows.map((r) => [r.person, r]))),
      () => setMore(new Map()),
    )
  }, [needMore, id, moreKind, game.mode, game.info?.date])
  useEffect(() => {
    if (view !== 'attributes' || game.mode !== 'game') return
    api.squadAttributes(id).then(
      (rows) => setAttributes(new Map(rows.map((r) => [r.person, r.attributes]))),
      () => setAttributes(new Map()),
    )
  }, [view, id, game.mode, game.info?.date])

  const sel = tactics && selectionOf(tactics)
  // Casa na equipa (GR, DD... e SB1–SB7 nos suplentes); nas reservas, a do onze delas
  const placeOf = (pid: number) => {
    if (reserves) {
      const r = reserveLineup?.starters.find((s) => s.person === pid)
      if (r) return shortRole(r.role)
      return reserveLineup?.bench.find((s) => s.person === pid)?.role ?? null
    }
    const spot = sel ? spotOf(sel, pid) : undefined
    return spot?.kind === 'starter'
      ? shortRole(tactics?.starters[spot.index]?.role ?? '')
      : spot?.kind === 'bench'
        ? `SB${spot.index + 1}`
        : null
  }

  const entries: Entry[] = !club
    ? []
    : view === 'staff'
      ? club.staff.map((s) => ({
          id: s.id,
          number: '',
          badge: '',
          name: shortListName(s.listName),
          detail: s.job ?? '',
        }))
      : players.map((p) => ({
          id: p.id,
          spot: sel ? spotOf(sel, p.id) : undefined,
          number: criterion === 'age' ? (p.age ?? '') : (p.squadNumber ?? ''),
          badge: placeOf(p.id) ?? '',
          name: squadName(p),
          detail: p.position,
          player: p,
        }))

  const table = view !== 'traditional' && view !== 'staff'
  // Casas da equipa, Limpar Equipa e pôr/tirar: em todas as vistas dos jogadores (nas reservas, o onze delas)
  const teamView = !reserves && view !== 'staff'
  const reserveView = reserves && mine && view !== 'staff' && !!reserveLineup
  // Os do plantel principal que o adjunto põe nas reservas (não estão na lista delas)
  const guests = reserveLineup ? [...reserveLineup.starters, ...reserveLineup.bench].filter((s) => s.firstTeam) : []
  const rowCount = table ? players.length : entries.length

  const open = (e: { id: number } | undefined) => e && nav.go({ kind: 'person', id: e.id })

  // Teclado: setas andam na grade de 2 colunas, Enter abre, Esc/Backspace voltam
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.altKey) return
      // Nas tabelas do Vêr, uma coluna só
      const steps: Record<string, number> = table
        ? { ArrowUp: -1, ArrowDown: 1 }
        : { ArrowUp: -2, ArrowDown: 2, ArrowLeft: -1, ArrowRight: 1 }
      const step = steps[e.key]
      if (step !== undefined && tab === 'squad') {
        e.preventDefault()
        setSelected((s) => {
          const next = Math.max(0, Math.min(rowCount - 1, s + step))
          gridRef.current?.querySelector(`[data-row="${next}"]`)?.scrollIntoView({ block: 'nearest' })
          return next
        })
      } else if (e.key === 'Enter' && tab === 'squad') {
        open(table ? players[selected] : entries[selected])
      } else if (e.key === 'Escape' || e.key === 'Backspace') {
        nav.back()
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  })

  const division = club?.division

  // Lugar de treinador vago: "Concorrer ao Lugar", como no CM
  const [vacancy, setVacancy] = useState<{
    club: number
    text: string | null
  } | null>(null)
  const nationId = club?.nationId ?? null
  const ownClub = club?.club.id === game.info?.club.id
  useEffect(() => {
    if (game.mode !== 'game' || ownClub || nationId === null) return
    api.jobsView(nationId).then(
      (j) => {
        const row = j.rows.find((r) => r.club.id === id)
        setVacancy(row?.vacant && !row.applied ? { club: id, text: null } : null)
      },
      () => setVacancy(null),
    )
  }, [game.mode, ownClub, nationId, id])
  const apply = async () => {
    try {
      const text = await api.applyJob(id)
      setVacancy({ club: id, text })
    } catch (e) {
      setVacancy({ club: id, text: String(e) })
    }
  }

  // Menu do clube, como o ▸ da faixa do CM: reservas/principal, os clubes ligados, a divisão e a nação
  const openClubMenu = (e: React.MouseEvent) => {
    const r = e.currentTarget.getBoundingClientRect()
    // O botão fica no canto direito: o menu abre para a esquerda, alinhado pela direita
    setClubMenu(clubMenu ? null : { x: r.right, y: r.bottom + 2 })
    if (division && !divisionClubs)
      api.getCompetition(division.id).then(
        (c) => setDivisionClubs(c.clubs),
        () => setDivisionClubs([]),
      )
  }
  const clubMenuItems = (): MenuNode[] => {
    if (!club) return []
    const items: MenuNode[] = []
    if (mine && !reserves && club.reservesName)
      items.push({
        label: 'Elenco de Reservas',
        onSelect: () => nav.go({ kind: 'club', id, reserves: true }),
      })
    if (reserves)
      items.push({
        label: 'Elenco Principal',
        onSelect: () => nav.go({ kind: 'club', id }),
      })
    // Numa selecção, a outra da nação (a sub-21 ou a principal)
    if (club.isNationalTeam)
      for (const other of club.parent ? [club.parent] : club.affiliates)
        items.push({ label: other.name, onSelect: () => nav.go({ kind: 'club', id: other.id }) })
    // As equipas B/II (Bayern Munich II...) são outros clubes: ficam na lista da divisão delas
    const others = (divisionClubs ?? [])
      .filter((c) => c.club.id !== id)
      .sort((a, b) => a.club.shortName.localeCompare(b.club.shortName))
      .map((c) => ({
        label: c.club.shortName,
        onSelect: () => nav.go({ kind: 'club', id: c.club.id }),
      }))
    if (division) {
      if (items.length) items.push('separator')
      items.push({
        label: division.name,
        children: others.length ? others : undefined,
        onSelect: () => nav.go({ kind: 'competition', id: division.id }),
      })
    }
    if (club.nationId !== null && club.nation)
      items.push({
        label: club.nation,
        onSelect: () => nav.go({ kind: 'nation', id: club.nationId! }),
      })
    return items
  }

  const filterOptions: MenuOption<string>[] = reserves
    ? [...FILTER_OPTIONS, 'separator', { key: 'seniors', label: 'Incluir Seniores' }]
    : mine
      ? club?.reservesName
        ? [...FILTER_OPTIONS, 'separator', { key: 'reserves', label: 'Time de Reservas' }]
        : FILTER_OPTIONS
      : FILTER_OPTIONS
  const filterChecked = (key: string) => {
    if (key === 'seniors') return filter.seniors
    if (key === 'reserves') return filter.reserves
    if (key === 'ghosts') return filter.ghosts
    const [group, value = ''] = key.split(':')
    return group === 'line' ? filter.line === value : group === 'side' ? filter.side === value : filter.avail === value
  }
  const changeFilter = (key: string) => {
    const [group, value = ''] = key.split(':')
    setFilter((f) =>
      key === 'seniors'
        ? { ...f, seniors: !f.seniors }
        : key === 'reserves'
          ? { ...f, reserves: !f.reserves }
          : key === 'ghosts'
            ? { ...f, ghosts: !f.ghosts }
            : group === 'line'
              ? { ...f, line: value }
              : group === 'side'
                ? { ...f, side: value }
                : // Disponíveis / Indisponíveis: um clique marca, outro desmarca
                  {
                    ...f,
                    avail: f.avail === value ? '' : (value as Filter['avail']),
                  },
    )
    setSelected(0)
  }
  const filtered = filter.line || filter.side || filter.avail

  return (
    <div className="relative flex h-full flex-col">
      <ScreenHeader
        club={club?.club}
        eyebrow={
          club && (
            <>
              <span className="text-cm-orange">{club.division?.name ?? club.status ?? ''}</span>
              {club.leaguePosition != null && (
                <span className="rounded bg-black/40 px-1.5 text-cm-yellow">{club.leaguePosition}º lugar</span>
              )}
              {reserves && <span className="rounded bg-cm-dlgdeep px-1.5 text-cm-mint">Reservas</span>}
            </>
          )
        }
        title={club ? (reserves ? (club.reservesName ?? `Reservas ${club.club.name}`) : club.club.name) : ''}
        right={
          <>
            {club?.stadium && (
              <span className="hidden rounded-md bg-black/30 px-3 py-1.5 font-mono text-[12px] text-cm-dim xl:inline">
                Estádio: <b className="text-white">{club.stadium}</b>
                {club.stadiumCapacity ? (
                  <>
                    {' '}
                    · Capacidade: <b className="text-white">{club.stadiumCapacity.toLocaleString('pt-BR')}</b>
                  </>
                ) : null}
              </span>
            )}
            {!reserves && <InviteButton clubId={id} />}
            {vacancy?.club === id &&
              (vacancy.text === null ? (
                <button
                  className="h-8 rounded bg-cm-orange px-4 font-title text-[15px] font-bold text-black hover:brightness-110"
                  onClick={() => void apply()}
                >
                  Concorrer ao Lugar
                </button>
              ) : (
                <span className="rounded bg-black/60 px-2 py-1 text-[13px] text-cm-yellow">{vacancy.text}</span>
              ))}
            {club && (
              <button
                data-menu-anchor
                className="cm-purple flex h-8 w-9 items-center justify-center text-[13px]"
                title="Menu do clube"
                aria-expanded={!!clubMenu}
                onClick={openClubMenu}
              >
                ▸
              </button>
            )}
          </>
        }
      />
      <Tabs
        tabs={TABS.map((t) =>
          t.key === 'next' || t.key === 'fixtures'
            ? { ...t, disabled: fixtures.length === 0 }
            : t.key === 'transfers'
              ? { ...t, disabled: game.mode !== 'game' }
              : t,
        )}
        active={tab}
        onChange={setTab}
      />

      {tab === 'squad' && (
        <div className="mx-2 mt-2 flex shrink-0 items-center gap-1.5 rounded-md bg-cm-headdeep px-2 py-1.5">
          <PurpleMenu
            label="Ver"
            options={VIEWS}
            value={view}
            onChange={(v) => {
              setView(v)
              saveView(v)
              setHeaderSort(null)
              setSelected(0)
            }}
          />
          {view === 'more' ? (
            <PurpleMenu label="Competições" options={MORE_COMPETITIONS} value={moreKind} onChange={setMoreKind} />
          ) : view === 'attributes' ? (
            <PurpleMenu label="Atributos" options={ATTRIBUTE_GROUPS} value={group} onChange={setGroup} />
          ) : (
            <PurpleMenu
              label="Critério"
              options={CRITERIA}
              value={criterion}
              disabled={view === 'staff'}
              onChange={(c) => {
                setCriterion(c)
                setHeaderSort(null)
                setSelected(0)
              }}
            />
          )}
          <div className="flex-1" />
          {mine && (
            <button
              className="cm-purple h-6 w-40"
              disabled={reserves ? !reserveView || !reserveLineup?.picks.length : !tactics || !teamView}
              onClick={() => void (reserves ? setPicks([]) : clearTeam())}
            >
              Limpar Time
            </button>
          )}
          {mine && (
            <button
              className="cm-purple h-6 w-40"
              disabled={!game.info?.numbersOpen}
              title={game.info?.numbersOpen ? undefined : 'Os números só podem ser mudados na pré-temporada'}
              onClick={() => nav.go({ kind: 'squadNumbers' })}
            >
              Números
            </button>
          )}
          <PurpleMenu
            label={filtered || filter.seniors ? 'Filtrar ✓' : 'Filtrar'}
            options={filterOptions}
            checked={filterChecked}
            onChange={changeFilter}
            disabled={view === 'staff'}
            align="right"
          />
        </div>
      )}

      <div className="mx-2 mt-2 flex min-h-0 flex-1 flex-col">
        <ErrorBox className="mb-2">{error}</ErrorBox>
        {club && tab === 'squad' && (
          <>
            {/* Casas da equipa: arraste um jogador para uma casa (ou para outro jogador) para mudar o lugar */}
            <div className="mb-2 flex shrink-0 flex-wrap items-center gap-0.5 rounded-md bg-cm-surface px-3 py-1.5">
              <span className="mr-2 font-mono text-[12px] font-bold uppercase tracking-[0.12em] text-cm-orange">
                {view === 'staff'
                  ? 'Staff'
                  : view === 'traditional'
                    ? criterionLabel(criterion)
                    : view === 'more'
                      ? `Estatísticas - ${MORE_COMPETITIONS.find((c) => c.key === moreKind)?.label}`
                      : view === 'attributes'
                        ? ATTRIBUTE_GROUPS.find((g) => g.key === group)?.title
                        : VIEW_TITLE[view]}
              </span>
              {mine && tactics && teamView && (
                <>
                  {tactics.starters.map((s, i) => {
                    const b = drag.bind({ kind: 'starter', index: i }, shortRole(s.role))
                    return (
                      <span
                        key={`s${i}`}
                        {...b}
                        title={s.player?.listName ?? 'vazio'}
                        className="cm-chip min-w-[38px] cursor-grab px-1 text-center text-[12px]"
                      >
                        {shortRole(s.role)}
                      </span>
                    )
                  })}
                  {/* Banco fixo de 9, como no CM: arraste um jogador para uma casa SB vazia para o pôr no banco */}
                  {Array.from({ length: BENCH }, (_, i) => {
                    const p = tactics.bench[i]
                    const b = drag.bind({ kind: 'bench', index: i }, `SB${i + 1}`)
                    return (
                      <span
                        key={`b${i}`}
                        {...b}
                        title={p?.listName ?? 'vazio'}
                        className={`min-w-[38px] cursor-grab px-1 text-center text-[12px] ${p ? 'cm-chip' : 'cm-chip !bg-cm-headdeep !text-cm-purpledim'}`}
                      >
                        SB{i + 1}
                      </span>
                    )
                  })}
                  <span className="ml-2 self-center text-[11px] text-cm-dim">
                    Arraste para trocar · clique no número ou na casa para colocar/tirar
                  </span>
                </>
              )}
              {reserveView && (
                <span className="ml-2 self-center text-[11px] text-cm-dim">
                  {reserveLineup.picks.length
                    ? `Você escolheu ${reserveLineup.picks.length} · o auxiliar completa o onze`
                    : 'O auxiliar escolhe o onze'}{' '}
                  · clique no número ou na casa para colocar/tirar do time das reservas
                </span>
              )}
              {reserveView && (
                <label
                  className="ml-2 flex cursor-pointer items-center gap-1 self-center text-[11px] text-cm-lilac"
                  title="O auxiliar desce até 4 do elenco principal com poucos minutos ou de volta de lesão"
                >
                  <input
                    type="checkbox"
                    checked={reserveLineup.rhythm}
                    onChange={(e) => void api.setReserveRhythm(e.target.checked).then(setReserveLineup)}
                  />
                  Usar o elenco principal para ganhar ritmo
                </label>
              )}
              {reserveView && guests.length > 0 && (
                <span className="ml-2 self-center text-[11px] text-cm-mint" title="Do elenco principal, para ganhar ritmo">
                  Descem para ganhar ritmo: {guests.map((g) => `${shortListName(g.name)} (${shortRole(g.role)})`).join(', ')}
                </span>
              )}
            </div>
            <div ref={gridRef} className="min-h-0 flex-1 overflow-auto">
              {table && players.length ? (
                <SquadTable
                  view={view}
                  extra={{ more, attributes, group }}
                  rows={players.map((p, i) => ({ p, place: placeOf(p.id), entry: entries[i] }))}
                  selected={selected}
                  onSelect={setSelected}
                  onOpen={(pid) => open({ id: pid })}
                  header={{ text: headerText, onClick: clickHeader }}
                  bind={mine && tactics && !reserves ? drag.bind : undefined}
                  onToggle={reserveView ? toggleReserve : mine && tactics && teamView ? (e) => void toggle(e) : undefined}
                />
              ) : !table && entries.length ? (
                <SquadGrid
                  entries={entries}
                  selected={selected}
                  onSelect={setSelected}
                  onOpen={open}
                  header={view === 'staff' ? undefined : { text: headerText, onClick: clickHeader }}
                  numbers={criterion === 'number' || criterion === 'age' || headerSort?.label === 'Nº'}
                  bind={mine && tactics && !reserves ? drag.bind : undefined}
                  onToggle={reserveView ? toggleReserve : mine && tactics && teamView ? (e) => void toggle(e) : undefined}
                />
              ) : (
                <Empty>{filtered ? 'Nenhum jogador com este filtro.' : 'Ninguém registrado.'}</Empty>
              )}
            </div>
          </>
        )}
        {tab !== 'squad' && (
          <div className="flex min-h-0 flex-1 flex-col overflow-hidden rounded-md bg-cm-surface">
            {club && tab === 'info' && <Info c={club} mine={mine} />}
            {tab === 'next' && (
              <MatchInfo
                key="next"
                clubId={id}
                fixtures={fixtures}
                start={nextMatch ? fixtures.indexOf(nextMatch) : fixtures.length}
                empty="Não há mais jogos marcados."
              />
            )}
            {tab === 'last' && (
              <MatchInfo
                key="last"
                clubId={id}
                fixtures={fixtures}
                start={lastMatch ? fixtures.indexOf(lastMatch) : -1}
                empty="Ainda não jogou."
              />
            )}
            {tab === 'transfers' && <TransfersPanel clubId={id} />}
            {tab === 'fixtures' &&
              (reserves || !mine ? (
                <ClubFixtureList clubId={id} fixtures={reserves ? reserveFixtures : fixtures} />
              ) : (
                <ClubFixtureList
                  clubId={id}
                  fixtures={fixtures}
                  selected={picked?.id ?? null}
                  onSelect={setPicked}
                  actions={
                    <FriendlyActions
                      selected={picked}
                      onCancelled={() => {
                        setPicked(null)
                        setReload((r) => r + 1)
                      }}
                    />
                  }
                />
              ))}
          </div>
        )}
      </div>

      {/* Atalhos inferiores do CM; o Treino só no clube do treinador */}
      <div className="mt-2">
        <Tabs
          tabs={[
            { key: 'tactics', label: 'Táticas', icon: ClipboardList },
            { key: 'training', label: 'Treino', disabled: !mine, icon: Dumbbell },
            { key: 'last', label: 'Último Jogo', disabled: !lastMatch, icon: History },
            // Num clube de reservas ou juniores, o atalho leva à Equipa Principal
            club?.parent
              ? { key: 'parent', label: 'Time Principal', icon: Shield }
              : {
                  key: 'division',
                  icon: Trophy,
                  // Com o lugar na liga, como o "4º A" do CM
                  label: division ? `${club?.leaguePosition != null ? `${club.leaguePosition}º ` : ''}${division.shortName}` : '-',
                  disabled: !division,
                },
            { key: 'history', label: 'Histórico', icon: ScrollText },
          ]}
          active={tab === 'last' ? 'last' : ''}
          onChange={(k) => {
            if (k === 'last') setTab('last')
            if (k === 'division' && division) nav.go({ kind: 'competition', id: division.id })
            if (k === 'parent' && club?.parent) nav.go({ kind: 'club', id: club.parent.id })
            if (k === 'tactics') nav.go({ kind: 'tactics', id })
            if (k === 'training') nav.go({ kind: 'training' })
            if (k === 'history') nav.go({ kind: 'clubHistory', id })
          }}
        />
      </div>
      <BottomBar onLeft={nav.canBack ? nav.back : undefined} onRight={nav.canForward ? nav.forward : undefined} />
      {drag.ghost}
      {clubMenu && <CascadeMenu x={clubMenu.x} y={clubMenu.y} alignRight items={clubMenuItems()} onClose={() => setClubMenu(null)} />}
    </div>
  )
}
