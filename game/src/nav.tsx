import { createContext, useCallback, useContext, useEffect, useMemo, useState } from 'react'
import type { ReactNode } from 'react'

// Navegação entre telas com histórico, como os botões ◀ ▶ e Atrás/Seguinte do CM.

export type Screen =
  | { kind: 'search' }
  /** `latest`: abre na mensagem mais recente (a que uma acção acabou de deixar); `id`: a que
   * estava aberta (ao voltar de um nome clicado nela). */
  | { kind: 'news'; latest?: boolean; id?: number }
  | { kind: 'person'; id: number; tab?: string }
  | { kind: 'contract'; id: number }
  | { kind: 'squadNumbers' }
  | { kind: 'training' }
  | { kind: 'match'; id: number }
  | { kind: 'board' }
  | { kind: 'jobs' }
  | { kind: 'press'; id: number }
  | { kind: 'compare'; a: number; b: number }
  | { kind: 'worldTransfers' }
  | { kind: 'career' }
  /** Visão Geral do treinador (5.0). */
  | { kind: 'overview' }
  /** Opções Jogo: Estatísticas dos Técnicos e Quadro de Honra. */
  | { kind: 'managers' }
  | { kind: 'honours' }
  /** Opções Jogo: Informações do Jogo. */
  | { kind: 'gameDetails' }
  | { kind: 'club'; id: number; reserves?: boolean; tab?: string }
  | { kind: 'tactics'; id: number }
  | { kind: 'clubHistory'; id: number }
  | { kind: 'competitions' }
  | { kind: 'competition'; id: number; tab?: string }
  | { kind: 'nations' }
  | { kind: 'nation'; id: number }
  /** Marcar amigáveis: Amistoso em Casa, Amistoso Fora ou Excursão. */
  | { kind: 'friendly'; mode: 'home' | 'away' | 'tour' }

type Nav = {
  current: Screen
  go: (s: Screen) => void
  /** Troca a tela actual no histórico sem andar (guarda o que ela tem aberto, para o voltar). */
  replace: (s: Screen) => void
  back: () => void
  forward: () => void
  canBack: boolean
  canForward: boolean
  /** Conta cada pedido de navegação (também para a tela onde já se está). */
  seq: number
}

const NavContext = createContext<Nav | null>(null)

export function NavProvider({ children }: { children: ReactNode }) {
  const [state, setState] = useState<{ stack: Screen[]; index: number; seq: number }>({
    stack: [{ kind: 'search' }],
    index: 0,
    seq: 0,
  })

  const go = useCallback((s: Screen) => {
    setState(({ stack, index, seq }) => {
      const cur = stack[index]
      if (JSON.stringify(cur) === JSON.stringify(s)) return { stack, index, seq: seq + 1 }
      // Ir para uma tela nova descarta o "avançar", como num navegador
      return { stack: [...stack.slice(0, index + 1), s], index: index + 1, seq: seq + 1 }
    })
  }, [])
  const replace = useCallback((s: Screen) => {
    setState((st) => {
      if (JSON.stringify(st.stack[st.index]) === JSON.stringify(s)) return st
      const stack = [...st.stack]
      stack[st.index] = s
      return { ...st, stack }
    })
  }, [])
  const back = useCallback(() => setState((st) => ({ ...st, index: Math.max(0, st.index - 1), seq: st.seq + 1 })), [])
  const forward = useCallback(() => setState((st) => ({ ...st, index: Math.min(st.stack.length - 1, st.index + 1), seq: st.seq + 1 })), [])

  const value = useMemo(
    () => ({
      current: state.stack[state.index] ?? { kind: 'search' },
      go,
      replace,
      back,
      forward,
      canBack: state.index > 0,
      canForward: state.index < state.stack.length - 1,
      seq: state.seq,
    }),
    [state, go, replace, back, forward],
  )
  return <NavContext.Provider value={value}>{children}</NavContext.Provider>
}

// eslint-disable-next-line react-refresh/only-export-components
export function useNav() {
  const nav = useContext(NavContext)
  if (!nav) throw new Error('useNav fora do NavProvider')
  return nav
}

/** Esc / Backspace voltam para a tela anterior (fora de campos de texto). */
// eslint-disable-next-line react-refresh/only-export-components
export function useEscBack() {
  const nav = useNav()
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.key === 'Escape' || e.key === 'Backspace') && !(document.activeElement instanceof HTMLInputElement)) {
        nav.back()
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [nav])
}

/** O que cada tela do histórico tem aberto (aba, vista, página...), para voltar a ela igual. */
const screenMemo = new WeakMap<Screen, Record<string, unknown>>()

/** Um `useState` lembrado na entrada do histórico onde a tela foi aberta: ◀ / Atrás voltam com
 * a aba e a vista como estavam. `name` tem de ser único na tela. */
// eslint-disable-next-line react-refresh/only-export-components
export function useScreenState<T>(name: string, initial: T | (() => T)) {
  const [own] = useState(useNav().current)
  const state = useState<T>(() => {
    const saved = screenMemo.get(own)
    if (saved && name in saved) return saved[name] as T
    return typeof initial === 'function' ? (initial as () => T)() : initial
  })
  const value = state[0]
  useEffect(() => {
    screenMemo.set(own, { ...screenMemo.get(own), [name]: value })
  }, [own, name, value])
  return state
}
