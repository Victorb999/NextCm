import { ArrowLeftRight, ChevronDown, Eraser, History, Pencil } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { api } from '../api'
import type { ClubProfile } from '../bindings/ClubProfile'
import type { ClubTactics } from '../bindings/ClubTactics'
import type { LastLineup } from '../bindings/LastLineup'
import type { Selection } from '../bindings/Selection'
import type { TacticPlayer } from '../bindings/TacticPlayer'
import InstructionsDialog from '../components/InstructionsDialog'
import LastLineupView from '../components/LastLineupView'
import LoadFileDialog from '../components/LoadFileDialog'
import PlayerOrdersDialog from '../components/PlayerOrdersDialog'
import TextDialog from '../components/TextDialog'
import { BottomBar, ErrorBox, Link, PanelTitle, PurpleMenu } from '../components/Screen'
import { InstructionsSummary, Pitch, Row, RowHeader } from '../components/TacticsBoard'
import {
  TACTICS_MENU,
  TACTICS_VIEWS,
  fullName,
  hasOrders,
  loadRestFilter,
  moveOnPitch,
  ordersOf,
  shortRole,
  saveRestFilter,
  surname,
  unavailable,
  useRunArrow,
  viewLabel,
  viewValue,
  withOrders,
  type RestFilter,
  type TacticsView,
} from '../tactics'
import { initials } from '../format'
import { useGame } from '../game'
import { useEscBack, useNav, useScreenState } from '../nav'
import { BENCH, sameSpot, selectionOf, swap, useDragSwap, type Spot } from '../selection'

/**
 * Tela "Tácticas <clube>". No clube do treinador as mudanças valem na hora (arrastar troca,
 * clicar no número ou na casa põe/tira da equipa); Cancelar volta ao que estava ao abrir.
 */
export default function TacticsPage({ id }: { id: number }) {
  const nav = useNav()
  const game = useGame()
  useEscBack()
  const [t, setT] = useState<ClubTactics | null>(null)
  const [club, setClub] = useState<ClubProfile | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [instructions, setInstructions] = useState(false)
  // Filtro "Equipa de Reservas": mostra as reservas no resto do plantel, para as relacionar
  const [withReserves, setWithReserves] = useState(false)
  // Mostrar no Resto do Elenco os de enchimento e os que não podem jogar
  const [rest, setRestState] = useState<RestFilter>(loadRestFilter)
  const setRest = (patch: Partial<RestFilter>) =>
    setRestState((r) => {
      const next = { ...r, ...patch }
      saveRestFilter(next)
      return next
    })
  // Jogador com o diálogo das instruções individuais aberto
  const [ordersFor, setOrdersFor] = useState<TacticPlayer | null>(null)
  // O Vêr: o que a coluna da direita da lista mostra (posição, condição, golos, instruções...)
  const [view, setView] = useScreenState<TacticsView>('view', 'position')
  // O Último Jogo aberto (a escalação do último jogo do clube)
  const [last, setLast] = useState<LastLineup | null>(null)
  const openLast = () =>
    api.lastLineup(id).then(
      (l) => (l ? setLast(l) : setError('O clube ainda não jogou nenhum jogo.')),
      (e) => setError(String(e)),
    )
  const col = (p: TacticPlayer) => (view === 'position' || !t ? undefined : viewValue(view, p, ordersOf(t, p.id)))
  // Carregar / Gravar Táctica abertos
  const [fileDialog, setFileDialog] = useState<'load' | 'save' | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  // A escolha ao abrir a tela, para o Cancelar
  const original = useRef<Selection | null>(null)
  // Troca em dois cliques (Substituir no banco, ⇄ no onze): o primeiro escolhido, à espera do outro
  const [pending, setPending] = useState<Spot | null>(null)
  const changed = useRef(false)

  useEffect(() => {
    api.getClubTactics(id).then(
      (tt) => {
        original.current = selectionOf(tt)
        setT(tt)
      },
      (e) => setError(String(e)),
    )
    api.getClub(id).then(setClub, () => {})
  }, [id])

  const colours = club?.club.fg && club?.club.bg ? { fg: club.club.fg, bg: club.club.bg } : { fg: '#ffffff', bg: '#3a3a3a' }
  const name = club?.club.shortName ?? t?.clubName ?? ''
  const editable = !!t?.editable

  /** Grava a escolha já (a táctica do jogo muda na hora) e mostra o resultado. */
  const apply = async (sel: Selection) => {
    try {
      setT(await api.setTactics(sel))
      changed.current = true
      setError(null)
      const info = await api.gameInfo()
      if (info) game.update(info)
    } catch (e) {
      setError(String(e))
    }
  }

  const toggle = async (player: number) => {
    if (!t) return
    try {
      const next = await api.togglePlayer(selectionOf(t), player)
      await apply(selectionOf(next))
    } catch (e) {
      setError(String(e))
    }
  }

  // Seta de movimento a ser desenhada com o botão direito
  const arrow = useRunArrow(t, (sel) => void apply(sel))

  const drag = useDragSwap({
    enabled: editable,
    // Com um jogador escolhido (Substituir ou ⇄), clicar noutro (lista ou campo) troca os dois
    onClick: (spot) => {
      if (!pending || !t || sameSpot(pending, spot)) return
      setPending(null)
      void apply(swap(selectionOf(t), pending, spot))
    },
    onDrop: (from, to) => {
      if (t) void apply(swap(selectionOf(t), from, to))
    },
    // Soltar um titular num lugar vazio do campo muda a posição (e a função) dele
    onDropPitch: (from, x, y) => {
      if (!t || from.kind !== 'starter') return
      const sel = moveOnPitch(t, from.index, x, y)
      if (sel) void apply(sel)
    },
  })

  const cancel = async () => {
    if (changed.current && original.current) {
      try {
        await api.setTactics(original.current)
        const info = await api.gameInfo()
        if (info) game.update(info)
      } catch (e) {
        return setError(String(e))
      }
    }
    nav.back()
  }

  const label = (p: TacticPlayer | null | undefined, fallback: string) => (p ? surname(p.listName) : fallback)
  const toggler = (p: TacticPlayer) => (editable ? () => void toggle(p.id) : undefined)

  const headButton =
    'flex h-[34px] items-center gap-1.5 rounded-md bg-cm-raised px-3 text-[13px] font-semibold text-cm-mint hover:bg-cm-hover disabled:text-white/25 disabled:hover:bg-cm-raised'
  const picking = pending !== null
  const hint = pending?.kind === 'starter' ? 'Clique em quem entra' : 'Clique no titular que sai'
  /** Escolhe (ou larga) o primeiro jogador da troca. */
  const choose = (spot: Spot) => setPending((cur) => (sameSpot(cur, spot) ? null : spot))
  const mark = (spot: Spot) => (sameSpot(pending, spot) ? 'wait' : picking ? 'pick' : undefined)

  return (
    <div className="flex h-full flex-col">
      {/* Cabeçalho: o nome da táctica abre o menu Tácticas; à direita, o Editar */}
      <div className="mx-2 mt-2 flex shrink-0 items-center gap-3 rounded-md bg-cm-surface px-3 py-2.5">
        <PurpleMenu
          label="Táticas"
          options={TACTICS_MENU}
          value={t && !t.custom ? String(t.formationIndex) : undefined}
          disabled={!editable}
          onChange={(k) => {
            if (k === 'instructions') setInstructions(true)
            else if (k === 'load' || k === 'save') setFileDialog(k)
            else if (t) void apply({ ...selectionOf(t), formation: Number(k), positions: [], auto: false })
          }}
          buttonClass="flex items-center gap-2 rounded-md py-1 pl-1 pr-2.5 text-left hover:bg-white/[0.06] disabled:hover:bg-transparent"
          trigger={
            <>
              <span
                className="flex size-10 shrink-0 items-center justify-center rounded font-title text-[16px] font-bold"
                style={{ color: colours.fg, background: colours.bg }}
              >
                {initials(name)}
              </span>
              <span className="min-w-0">
                <span className="flex items-center gap-2 text-[10px] font-bold font-mono uppercase tracking-[0.12em] text-cm-muted">
                  Táticas {name}
                  <span className="rounded bg-cm-dlgdeep px-1.5 tracking-wider text-cm-mint">
                    {t?.auto ? 'O auxiliar escolhe' : 'Tática ativa'}
                  </span>
                </span>
                <span className="block font-title text-[22px] font-bold leading-tight text-cm-orange">
                  {t?.formation}
                  {t?.custom && '*'}
                </span>
              </span>
              {editable && <ChevronDown size={16} className="text-cm-dim" />}
            </>
          }
        />
        <div className="ml-auto" />
        <PurpleMenu
          label="Ver"
          options={TACTICS_VIEWS}
          value={view}
          onChange={setView}
          buttonClass={headButton}
          trigger={
            <>
              Ver <ChevronDown size={14} />
            </>
          }
        />
        <button className={headButton} disabled={game.mode !== 'game'} onClick={() => void openLast()}>
          <History size={14} /> Último Jogo
        </button>
        {/* Limpar Time, como no Elenco: tira todos (antes do jogo o auxiliar preenche o que ficar vazio) */}
        <button
          className={headButton}
          disabled={!editable}
          onClick={() => {
            if (!t) return
            const sel = selectionOf(t)
            void apply({ ...sel, auto: false, starters: sel.starters.map(() => null), bench: [] })
          }}
        >
          <Eraser size={14} /> Limpar Time
        </button>
        <PurpleMenu
          label="Editar"
          align="right"
          options={[
            { key: 'auto', label: 'Auxiliar escolhe o time' },
            { key: 'reset', label: 'Restaurar as posições da tática' },
          ]}
          disabled={!editable}
          onChange={(k) => {
            if (k === 'auto' && t) void apply({ ...selectionOf(t), auto: true })
            if (k === 'reset' && t) void apply({ ...selectionOf(t), positions: [] })
          }}
          buttonClass={headButton}
          trigger={
            <>
              <Pencil size={14} /> Editar <ChevronDown size={14} />
            </>
          }
        />
      </div>
      <ErrorBox className="mx-2 mt-2">{error}</ErrorBox>
      {notice && <div className="mx-2 mt-2 rounded-md bg-cm-dlgdeep px-3 py-1.5 font-semibold text-cm-mint">{notice}</div>}
      {t && (
        <div className="mx-2 mt-2 flex min-h-0 flex-1 gap-2">
          {/* Onze, banco e resto do plantel numa coluna só, que rola */}
          <div className="flex min-h-0 w-[54%] flex-col gap-2 overflow-auto">
            <div className="shrink-0 overflow-hidden rounded-md bg-cm-surface">
              <PanelTitle
                title="Onze Titular"
                chip={`${t.starters.filter((s) => s.player).length}/11`}
                right={
                  pending ? (
                    <span className="font-bold text-cm-yellow">{hint}</span>
                  ) : (
                    t.coach && (
                      <Link onClick={() => nav.go({ kind: 'person', id: t.coachId! })} className="text-cm-magenta">
                        {t.coach}
                      </Link>
                    )
                  )
                }
              />
              <RowHeader place="Pos" action={editable ? 'Troca' : undefined} column={viewLabel(view)} />
              <div className="cm-zebra">
                {t.starters.map((s, i) => {
                  const spot: Spot = { kind: 'starter', index: i }
                  return s.player ? (
                    <Row
                      key={`s${i}`}
                      p={s.player}
                      column={col(s.player)}
                      kind="starter"
                      place={shortRole(s.role)}
                      bind={drag.bind(spot, label(s.player, s.role))}
                      onToggle={picking ? undefined : toggler(s.player)}
                      onOpen={() => nav.go({ kind: 'person', id: s.player!.id })}
                      onOrders={editable ? () => setOrdersFor(s.player!) : undefined}
                      ordered={hasOrders(t, s.player!.id)}
                      captain={t.takers.captain === s.player.id}
                      highlight={mark(spot)}
                      action={
                        editable && (
                          <span className="flex w-[84px] shrink-0 justify-end">
                            <button
                              onMouseDown={(e) => e.stopPropagation()}
                              onClick={() => choose(spot)}
                              title="Troca rápida: escolha depois quem entra"
                              className={`flex h-[22px] w-8 items-center justify-center rounded-[3px] ${
                                sameSpot(pending, spot) ? 'bg-cm-yellow text-black' : 'text-cm-muted hover:bg-white/10 hover:text-white'
                              }`}
                            >
                              <ArrowLeftRight size={15} />
                            </button>
                          </span>
                        )
                      }
                    />
                  ) : (
                    <div
                      key={`s${i}`}
                      {...drag.bind(spot, s.role)}
                      className={`flex h-[30px] items-center gap-2 px-3 text-[14px] ${picking ? 'cursor-pointer hover:!bg-cm-yellow/15' : ''}`}
                    >
                      <span className="w-8 shrink-0" />
                      <span className="w-12 shrink-0 text-[11px] font-bold text-cm-yellow">{shortRole(s.role)}</span>
                      <span className="italic text-cm-dim">— vazio: arraste alguém para cá —</span>
                    </div>
                  )
                })}
              </div>
            </div>
            <div className="shrink-0 overflow-hidden rounded-md bg-cm-surface">
              <PanelTitle
                title="Banco de Suplentes"
                chip="SB1 – SB9"
                right={pending && <span className="font-bold text-cm-yellow">{hint}</span>}
              />
              <RowHeader place="Slot" action={editable ? 'Ação' : undefined} column={viewLabel(view)} />
              {/* Banco fixo de 9: as casas vazias também recebem jogadores arrastados */}
              <div className="cm-zebra">
                {Array.from({ length: editable ? BENCH : t.bench.length }, (_, i) => {
                  const p = t.bench[i]
                  const spot: Spot = { kind: 'bench', index: i }
                  return p ? (
                    <Row
                      key={`b${p.id}`}
                      p={p}
                      column={col(p)}
                      kind="bench"
                      place={`SB${i + 1}`}
                      bind={drag.bind(spot, label(p, ''))}
                      onToggle={picking ? undefined : toggler(p)}
                      onOpen={() => nav.go({ kind: 'person', id: p.id })}
                      highlight={mark(spot)}
                      action={
                        editable && (
                          <button
                            onMouseDown={(e) => e.stopPropagation()}
                            onClick={() => choose(spot)}
                            className={`w-[84px] shrink-0 rounded-[3px] text-[11px] font-bold uppercase leading-[20px] tracking-wide ${
                              sameSpot(pending, spot) ? 'bg-cm-yellow text-black' : 'bg-cm-purple text-white hover:bg-cm-purplelight'
                            }`}
                          >
                            {sameSpot(pending, spot) ? 'Cancelar' : 'Substituir'}
                          </button>
                        )
                      }
                    />
                  ) : (
                    <div
                      key={`b-empty${i}`}
                      {...drag.bind(spot, `SB${i + 1}`)}
                      className="flex h-[30px] items-center gap-2 px-3 text-[14px]"
                    >
                      <span className="w-8 shrink-0" />
                      <span className="w-12 shrink-0 text-[11px] font-bold text-cm-lilac">SB{i + 1}</span>
                      <span className="italic text-[#6a5a8a]">— vazio —</span>
                    </div>
                  )
                })}
              </div>
            </div>
            {editable && t.reserves.length > 0 && (
              <div className="shrink-0 overflow-hidden rounded-md bg-cm-surface">
                <PanelTitle
                  title="Resto do Elenco"
                  right={
                    <span className="flex items-center gap-3">
                      <label className="flex cursor-pointer items-center gap-1.5 text-[12px] text-cm-lilac">
                        <input type="checkbox" checked={rest.unavailable} onChange={(e) => setRest({ unavailable: e.target.checked })} />
                        Indisponíveis
                      </label>
                      {t.reserves.some((p) => p.ghost) && (
                        <label className="flex cursor-pointer items-center gap-1.5 text-[12px] text-cm-lilac">
                          <input type="checkbox" checked={rest.ghosts} onChange={(e) => setRest({ ghosts: e.target.checked })} />
                          Enchimento
                        </label>
                      )}
                      {t.reserves.some((p) => p.reserve) && (
                        <label className="flex cursor-pointer items-center gap-1.5 text-[12px] text-cm-lilac">
                          <input type="checkbox" checked={withReserves} onChange={(e) => setWithReserves(e.target.checked)} />
                          Time de Reservas
                        </label>
                      )}
                    </span>
                  }
                />
                <RowHeader place="" column={viewLabel(view)} />
                <div className="cm-zebra">
                  {t.reserves
                    .filter((p) => (withReserves || !p.reserve) && (rest.ghosts || !p.ghost) && (rest.unavailable || !unavailable(p)))
                    .toSorted((a, b) => a.positionOrder - b.positionOrder || a.listName.localeCompare(b.listName))
                    .map((p) => {
                      const spot: Spot = { kind: 'reserve', id: p.id }
                      return (
                        <Row
                          key={`r${p.id}`}
                          p={p}
                          column={col(p)}
                          kind="reserve"
                          place=""
                          bind={drag.bind(spot, label(p, ''))}
                          onToggle={picking ? undefined : toggler(p)}
                          onOpen={() => nav.go({ kind: 'person', id: p.id })}
                          highlight={mark(spot)}
                        />
                      )
                    })}
                </div>
              </div>
            )}
          </div>
          {/* O campo com toda a altura e, ao lado, o resumo das instruções */}
          <div className="flex min-h-0 min-w-0 flex-1 gap-2">
            <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden rounded-md bg-cm-surface">
              <PanelTitle
                title="Quadro Tático"
                chip={`${t.formation}${t.custom ? '*' : ''}`}
                right={
                  editable && (
                    <span
                      className="cursor-help text-cm-dim"
                      title="Arraste, ⇄ ou Substituir para trocar · botão direito e arrastar faz a seta (atacar/recuar) · clique no número para colocar/tirar · botão direito num jogador da lista: instruções individuais"
                    >
                      Como mexer ?
                    </span>
                  )
                }
              />
              <div className="flex min-h-0 flex-1 flex-col p-3">
                <Pitch t={t} colours={colours} bind={drag.bind} run={arrow.run} onRunStart={arrow.start} />
              </div>
            </div>
            <InstructionsSummary t={t} onEdit={editable ? () => setInstructions(true) : undefined} />
          </div>
        </div>
      )}
      {!t && <div className="flex-1" />}
      {drag.ghost}
      {last && <LastLineupView last={last} colours={colours} onBack={() => setLast(null)} />}
      {fileDialog === 'load' && t && (
        <LoadFileDialog
          title="Carregar Tática"
          load={api.listTactics}
          empty="Ainda não há táticas salvas. Grave uma com Salvar Tática."
          onCancel={() => setFileDialog(null)}
          onOk={(file) => {
            setFileDialog(null)
            api.loadTactic(selectionOf(t), file).then(
              (sel) => {
                setNotice(null)
                void apply(sel)
              },
              (e) => setError(String(e)),
            )
          }}
        />
      )}
      {fileDialog === 'save' && t && (
        <TextDialog
          title="Salvar Tática"
          initial={t.custom ? '' : t.formation}
          hint="As posições, as setas e as instruções, sem os jogadores."
          onCancel={() => setFileDialog(null)}
          onOk={(name) => {
            setFileDialog(null)
            api.saveTactic(selectionOf(t), name).then(
              (f) => setNotice(`Tática "${f.name}" salva.`),
              (e) => setError(String(e)),
            )
          }}
        />
      )}
      {instructions && t && (
        <InstructionsDialog
          initial={t.instructions}
          takers={t.takers}
          players={t.starters.flatMap((s) => (s.player ? [{ id: s.player.id, name: fullName(s.player.listName) }] : []))}
          onCancel={() => setInstructions(false)}
          onOk={(i, takers) => {
            setInstructions(false)
            void apply({ ...selectionOf(t), instructions: i, takers })
          }}
        />
      )}
      {ordersFor && t && (
        <PlayerOrdersDialog
          title={`${ordersFor.squadNumber ?? ''} ${fullName(ordersFor.listName)}`}
          clubId={t.clubId}
          personId={ordersFor.id}
          initial={ordersOf(t, ordersFor.id)}
          onCancel={() => setOrdersFor(null)}
          onOk={(o) => {
            setOrdersFor(null)
            void apply(withOrders(selectionOf(t), ordersFor.id, o))
          }}
        />
      )}
      <BottomBar left="Cancelar" right="Ok" onLeft={() => void cancel()} onRight={() => nav.back()} />
    </div>
  )
}
