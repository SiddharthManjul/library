import { useEffect, useState } from 'react'
import type { NodeInfo } from '../generated/protocol/NodeInfo'
import type { SessionState } from '../generated/protocol/SessionState'
import type { LibraryBridge } from '../shared/bridge'

declare global {
  interface Window {
    library: LibraryBridge
  }
}

export type NodeView =
  | { phase: 'connecting' }
  | { phase: 'ready'; info: NodeInfo; session: SessionState }
  | { phase: 'unavailable' }

/** Asks the local node who it is and whether a member is signed in, again whenever the node becomes ready. */
export function useNode(bridge: LibraryBridge): NodeView {
  const [view, setView] = useState<NodeView>({ phase: 'connecting' })
  useEffect(() => {
    // A reply from a previous node must never re-enable its workspace after a restart.
    let generation = 0
    let poll: ReturnType<typeof setTimeout> | undefined
    const load = async () => {
      const request = ++generation
      try {
        const [info, session] = await Promise.all([bridge.invoke('node.info'), bridge.invoke('session.state')])
        if (request === generation) setView({ phase: 'ready', info: info as NodeInfo, session: session as SessionState })
      } catch {
        if (request === generation) setView({ phase: 'unavailable' })
      }
      // Check sign-in again after this request finishes, without overlapping slow polls.
      if (request === generation) poll = setTimeout(load, 3000)
    }
    const invalidate = () => {
      generation++
      clearTimeout(poll)
    }
    const off = bridge.onNodeStatus((status) => {
      invalidate()
      if (status === 'ready') void load()
      else if (status === 'starting' || status === 'restarting') {
        setView({ phase: 'connecting' })
        // A slow startup handshake can time out without emitting ready. Keep
        // checking so Brain can recover without trusting the previous node.
        poll = setTimeout(load, 3000)
      }
      else setView({ phase: 'unavailable' })
    })
    void load()
    return () => {
      invalidate()
      off()
    }
  }, [bridge])
  return view
}
