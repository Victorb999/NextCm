import type { MarketStatus } from '../bindings/MarketStatus'
import type { PersonKind } from '../bindings/PersonKind'
import type { Position } from '../bindings/Position'
import type { SearchQuery } from '../bindings/SearchQuery'
import type { Side } from '../bindings/Side'
import { PLAYER_ATTRIBUTES } from '../attributes'

// Opções do diálogo de filtros, nos mesmos grupos do CM 01/02.

export const AGE_BANDS = [
  { key: '0-18', label: '0-18', max: 18 },
  { key: '19-25', label: '19-25', min: 19, max: 25 },
  { key: '26-30', label: '26-30', min: 26, max: 30 },
  { key: '31-35', label: '31-35', min: 31, max: 35 },
  { key: '36+', label: '36+', min: 36 },
] as const

export const POSITION_GROUPS: { key: string; label: string; positions: Position[] }[] = [
  { key: 'GR', label: 'GR', positions: ['GK'] },
  { key: 'Def', label: 'Def', positions: ['D', 'WB'] },
  { key: 'Med', label: 'Méd', positions: ['DM', 'M', 'AM'] },
  { key: 'Ava', label: 'Ava', positions: ['F'] },
]

export const SIDES: { key: Side; label: string }[] = [
  { key: 'left', label: 'Esquerda' },
  { key: 'center', label: 'Centro' },
  { key: 'right', label: 'Direita' },
]

// Situação no mercado (o antigo "Vêr" da pesquisa de jogadores)
export type Status = 'all' | MarketStatus
export const STATUSES: { key: Status; label: string }[] = [
  { key: 'all', label: 'Todos' },
  { key: 'transfer', label: 'Listados para transferência' },
  { key: 'loan', label: 'Listados para empréstimo' },
  { key: 'free', label: 'Sem contrato' },
]

// O cargo na pesquisa de staff (`jobs.id`; quem está sem clube guarda o último)
export const JOBS: { key: string; label: string }[] = [
  { key: '', label: 'Todos os cargos' },
  { key: '5', label: 'Treinador' },
  { key: '6', label: 'Auxiliar Técnico' },
  { key: '7', label: 'Treinador do Time B' },
  { key: '8', label: 'Preparador' },
  { key: '9', label: 'Olheiro' },
  { key: '10', label: 'Fisioterapeuta' },
  { key: '3', label: 'Diretor de Futebol' },
  { key: '12', label: 'Jogador/Treinador' },
  { key: '13', label: 'Jogador/Preparador' },
  { key: '14', label: 'Jogador/Fisioterapeuta' },
]

/** Atributos da aba Atributos dos filtros de staff, por ordem alfabética e com os nomes do perfil
 * (os de treino são os da aba Preparadores). */
export const STAFF_FILTER_ATTRIBUTES: [string, string][] = [
  ['adaptability', 'Adaptabilidade'],
  ['attacking', 'Ataque'],
  ['judgement', 'Avaliar Jogadores'],
  ['judging_potential', 'Avaliar Potencial'],
  ['determination', 'Determinação'],
  ['discipline', 'Disciplina'],
  ['physiotherapy', 'Fisioterapia'],
  ['man_handling', 'Gestão Humana'],
  ['youngsters', 'Jovens'],
  ['motivating', 'Motivação'],
  ['tactics', 'Tática'],
  ['coaching', 'Treinar'],
  ['coaching_gks', 'Treinar GR'],
  ['coaching_technique', 'Treinar Técnica'],
]

/** A lista da aba Atributos para jogadores ou staff. */
export const filterAttributes = (players: boolean) => (players ? PLAYER_ATTRIBUTES : STAFF_FILTER_ATTRIBUTES)

export type Filters = {
  text: string
  nationId: number | null
  age: string | null
  positionGroup: string | null
  side: Side | null
  /** Só os com o contrato a acabar. */
  expiring: boolean
  /** Lesões: só os lesionados ou sem eles. */
  injured: 'only' | 'exclude' | null
  /** Só os que aceitam vir para o clube do treinador. */
  interested: boolean
  /** "Incluir Plantel": com os do clube do treinador. */
  ownSquad: boolean
  /** Aba Atributos: o mínimo de cada atributo (sem a chave, 1). */
  attributes: Record<string, number>
  /** O "Igualar": quantos mínimos têm de bater (null = todos). */
  needed: number | null
  /** Jogadores: a situação no mercado. */
  status: Status
  /** Staff: só os sem clube, e o cargo ('' = todos). */
  noClub: boolean
  job: string
}

export const EMPTY_FILTERS: Filters = {
  text: '',
  nationId: null,
  age: null,
  positionGroup: null,
  side: null,
  expiring: false,
  injured: null,
  interested: false,
  ownSquad: true,
  attributes: {},
  needed: null,
  status: 'all',
  noClub: false,
  job: '',
}

/** `own`: o clube do treinador (para o "Incluir Plantel"). */
export function toQuery(f: Filters, kind: PersonKind, own?: number): SearchQuery {
  const age = AGE_BANDS.find((b) => b.key === f.age)
  const players = kind === 'players'
  return {
    text: f.text.trim() || undefined,
    kind,
    nationId: f.nationId ?? undefined,
    minAge: age && 'min' in age ? age.min : undefined,
    maxAge: age && 'max' in age ? age.max : undefined,
    positions: players ? POSITION_GROUPS.find((g) => g.key === f.positionGroup)?.positions : undefined,
    side: players ? (f.side ?? undefined) : undefined,
    expiring: players && f.expiring ? true : undefined,
    injured: players && f.injured ? f.injured === 'only' : undefined,
    interested: players && f.interested ? true : undefined,
    excludeClub: !f.ownSquad && own !== undefined ? own : undefined,
    ...attributeQuery(f, players),
  }
}

/** Os mínimos da aba Atributos que valem para este tipo de pesquisa. */
function attributeQuery(f: Filters, players: boolean): Pick<SearchQuery, 'attributes' | 'attributesNeeded'> {
  const keys = new Set(filterAttributes(players).map(([k]) => k))
  const attributes = Object.entries(f.attributes)
    .filter(([k, min]) => keys.has(k) && min > 1)
    .map(([key, min]) => ({ key, min }))
  if (!attributes.length) return {}
  return { attributes, attributesNeeded: f.needed !== null && f.needed < attributes.length ? f.needed : undefined }
}

/** Resumo dos filtros ativos, mostrado acima da lista (como "Famous players in your region"). */
export function describe(f: Filters, nationName: (id: number) => string | undefined): string {
  const parts: string[] = []
  if (f.text.trim()) parts.push(`"${f.text.trim()}"`)
  if (f.nationId !== null) parts.push(nationName(f.nationId) ?? '')
  if (f.age) parts.push(`${f.age} anos`)
  if (f.positionGroup) parts.push(POSITION_GROUPS.find((g) => g.key === f.positionGroup)!.label)
  if (f.side) parts.push(SIDES.find((s) => s.key === f.side)!.label)
  if (f.expiring) parts.push('contrato a acabar')
  if (f.injured) parts.push(f.injured === 'only' ? 'lesionados' : 'sem lesionados')
  if (f.interested) parts.push('interessados')
  if (!f.ownSquad) parts.push('sem o elenco')
  const set = Object.values(f.attributes).filter((v) => v > 1).length
  if (set) parts.push(`${f.needed !== null && f.needed < set ? f.needed : set}/${set} atributos`)
  return parts.length ? parts.join(' · ') : 'Todos'
}
