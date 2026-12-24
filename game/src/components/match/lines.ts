import type { ClubRef } from '../../bindings/ClubRef'
import type { LivePlayer } from '../../bindings/LivePlayer'
import type { LiveView } from '../../bindings/LiveView'

export const clubStyle = (c: ClubRef) => (c.fg && c.bg ? { color: c.fg, background: c.bg } : { color: '#fff', background: '#3a3a3a' })

/** As cores do clube com um brilho por cima (placar, botões das Tácticas). */
export const clubBand = (c: ClubRef) => ({
  color: c.fg && c.bg ? c.fg : '#fff',
  backgroundColor: c.fg && c.bg ? c.bg : '#3a3a3a',
  backgroundImage: 'linear-gradient(105deg, rgba(255,255,255,0.16), transparent 45%, rgba(0,0,0,0.2))',
})

/** Uma frase do relato, com o lado que a faz (para as cores da caixa). */
export type Line = {
  minute: number
  side: number | null
  text: string
  kind: string
  playerId: number | null
  last: boolean
  /** O resumo do lance inteiro (o gol com a assistência), para o aviso na tela. */
  summary?: string
}

/** A bola parou (saiu, falta, golo, defesa, substituição...): é aí que se pode ir às Tácticas. */
export const isStoppage = (l: Line) =>
  (l.last && ['goal', 'save', 'miss', 'yellow', 'red', 'injury', 'sub', 'tactics', 'half', 'end'].includes(l.kind)) ||
  (l.kind === 'play' && /arremesso|repôs|agarra/.test(l.text))

/** A frase do golo em si ("GOLO! ..."), a última de cada lance de golo. */
export const isGoalLine = (l: Line) => l.kind === 'goal' && l.text.startsWith('GOL')

/** " (pen)" ou " (falta)" num gol de bola parada, pelo fim do resumo do lance (`live.rs`). */
export const goalMark = (summary = '') => (summary.endsWith('De pênalti.') ? ' (pen)' : summary.endsWith('De falta.') ? ' (falta)' : '')

/** O aviso grande na tela: gols, expulsões e lesões, quando o relato chega à frase. */
export function flashOf(l: Line): { title: string; text: string } | null {
  if (isGoalLine(l)) return { title: 'GOOOL!', text: l.summary ?? l.text }
  if (l.kind === 'red' && l.last) return { title: 'EXPULSÃO!', text: l.text }
  if (l.kind === 'injury' && l.last) return { title: 'LESÃO', text: l.text }
  return null
}

/** Um pênalti convertido na disputa de pênaltis (a frase "X marcou!"). */
export const isPenGoal = (l: Line) => l.kind === 'pen' && l.last

/** A disputa de pênaltis até onde o relato já a contou: [casa, fora]; `null` sem disputa. */
export function pensSaid(said: Line[]): [number, number] | null {
  if (!said.some((l) => l.kind === 'shootout' || l.kind === 'pen' || l.kind === 'penmiss')) return null
  const n = (side: number) => said.filter((l) => isPenGoal(l) && l.side === side).length
  return [n(0), n(1)]
}

/** O nome do lance na caixa do relato; os de perigo só dizem o que foi na última frase. */
export function lineLabel(l: Line): string {
  if (l.kind === 'half' && !l.text.startsWith('Intervalo')) return 'Fim de Tempo'
  if (l.kind === 'pen' && l.last) return 'Pênalti Convertido'
  if (l.kind === 'penmiss' && l.last) return 'Pênalti Perdido'
  if (l.kind === 'pen' || l.kind === 'penmiss' || l.kind === 'shootout') return 'Disputa de Pênaltis'
  if (l.kind === 'goal') return isGoalLine(l) ? 'Gol' : 'Lance Perigoso'
  if (l.kind === 'save' || l.kind === 'miss') return l.last ? (l.kind === 'save' ? 'Defesa' : 'Chute Falhado') : 'Lance Perigoso'
  const labels: Record<string, string> = {
    yellow: 'Cartão Amarelo',
    red: 'Cartão Vermelho',
    injury: 'Lesão',
    sub: 'Substituição',
    tactics: 'Táticas',
    half: 'Intervalo',
    end: 'Final',
    start: 'Saída de Bola',
  }
  return labels[l.kind] ?? 'Lance'
}

/** O melhor em campo (o último lance do relato), quando o relato já o disse. */
export function manOfTheMatch(view: LiveView, said: Line[]) {
  const l = said.find((l) => l.kind === 'end' && l.playerId !== null)
  if (!l || l.side === null) return null
  const team = l.side === 0 ? view.home : view.away
  const p = [...team.players, ...team.out].find((p) => p.id === l.playerId)
  return p ? { player: p, club: team.club } : null
}

export const pct = (ok: number, all: number) => (all > 0 ? `${Math.round((100 * ok) / all)}%` : '-')

export const fullName = (p: LivePlayer) => p.listName.split(', ').reverse().join(' ')

/** A cor de uma nota (1–10): verde das boas, amarela das médias, vermelha das más. */
export const ratingColour = (r: number | null) =>
  r === null ? '#5a5a6a' : r >= 8 ? 'rgb(var(--c-mint))' : r >= 7 ? '#b6e35a' : r >= 6 ? '#f2d24b' : r >= 5 ? '#f29a3b' : '#ff5a5a'

/** Aba da partida: escura e arredondada; a selecionada com borda e texto amarelos, como no CM. */
export const matchTab = (selected: boolean) =>
  `flex h-8 min-w-0 flex-1 items-center justify-center truncate rounded px-2 ${
    selected
      ? 'bg-cm-hover font-bold text-cm-yellow ring-1 ring-inset ring-cm-yellow'
      : 'bg-cm-raised text-cm-muted hover:bg-cm-hover hover:text-white'
  }`

export type Pane =
  | 'panorama'
  | 'stats'
  | 'zones'
  | 'report'
  | 'homeData'
  | 'ratings'
  | 'results'
  | 'table'
  | 'awayData'
  | 'analysis'
  | 'post'
