import type { GameInfo } from '../bindings/GameInfo'
import type { MenuNode } from '../components/CascadeMenu'
import type { Screen } from '../nav'

/** Os diálogos que o menu do treinador abre (em `ManagerDialogs`). */
export type ManagerDialog = 'save' | 'holiday' | 'resign' | 'retire'

/** O menu amarelo do treinador (botão com o nome dele na coluna). */
export function managerMenu({
  info,
  go,
  onDialog,
}: {
  info: GameInfo
  go: (s: Screen) => void
  onDialog: (d: ManagerDialog) => void
}): MenuNode[] {
  const club = info.club
  return [
    { label: `Elenco ${club.shortName}`, onSelect: () => go({ kind: 'club', id: club.id }) },
    // Sem reservas com uma equipa B à parte (o core diz)
    ...(info.reservesName ? [{ label: info.reservesName, onSelect: () => go({ kind: 'club', id: club.id, reserves: true }) }] : []),
    // Só na pré-época ou com jogadores sem número (regra no core)
    ...(info.numbersOpen ? [{ label: 'Números Elenco', onSelect: () => go({ kind: 'squadNumbers' }) }] : []),
    { label: 'Táticas', onSelect: () => go({ kind: 'tactics', id: club.id }) },
    { label: 'Treinos', onSelect: () => go({ kind: 'training' }) },
    { label: 'Histórico', onSelect: () => go({ kind: 'clubHistory', id: club.id }) },
    'separator',
    { label: info.unreadNews ? `Notícias (${info.unreadNews})` : 'Notícias', onSelect: () => go({ kind: 'news' }) },
    { label: 'Pesquisa Jogador & Staff', onSelect: () => go({ kind: 'search' }) },
    { label: 'Confiança da Diretoria', onSelect: () => go({ kind: 'board' }) },
    { label: 'Informação de Empregos', onSelect: () => go({ kind: 'jobs' }) },
    { label: 'Transferências', onSelect: () => go({ kind: 'worldTransfers' }) },
    { label: 'Perfil do Treinador', onSelect: () => go({ kind: 'person', id: info.managerId }) },
    { label: 'Currículo', onSelect: () => go({ kind: 'career' }) },
    'separator',
    { label: 'Visão Geral', onSelect: () => go({ kind: 'overview' }) },
    { label: 'Ir de Férias', onSelect: () => onDialog('holiday') },
    ...(info.sacked ? [] : [{ label: 'Rescindir com Clube', onSelect: () => onDialog('resign') }]),
    { label: 'Aposentar-se', onSelect: () => onDialog('retire') },
  ]
}
