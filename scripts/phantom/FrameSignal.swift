    // The producer lock protects both the Rust state and the Swift sink.
    // Never call the sink under the lock or retain any Swift reference in Rust.
    private struct State: Sendable {
        var signal = PhantomTerminalSignal()
        var sinkConfigured = false
        var sink: Sink?

        mutating func publish(_ events: Events) -> Sink? {
            phantom_terminal_publish(&signal, events.rawValue, sink != nil) ? sink : nil
        }
    }

    private let state = Locked(State())

    @MainActor
    func configure(sink: @escaping Sink) {
        schedule(state.withLock { state in
            precondition(!state.sinkConfigured, "FrameDriverSignal sink configured twice")
            state.sinkConfigured = true
            state.sink = sink
            return state.publish([])
        })
    }

    func markDirty() { publish(.dirty) }
    func requestViewUpdate() { publish([.dirty, .viewUpdate]) }
    func requestImmediateTick() { publish([.dirty, .immediate]) }
    func requestShutdown() { publish(.shutdown) }
    fileprivate func publishDisplayLinkTick() { publish(.displayLink) }

    @MainActor
    func setLinkRunning(_ running: Bool) {
        schedule(state.withLock { state in
            state.signal.running = running
            return running ? nil : state.publish([])
        })
    }

    @MainActor
    fileprivate func setSuspended(_ suspended: Bool) {
        state.withLock { $0.signal.suspended = suspended }
    }

    @MainActor
    fileprivate func deferHiddenUpdates() {
        state.withLock { $0.signal.defer_updates = true }
    }

    @MainActor
    fileprivate func takePendingEvents() -> Events {
        state.withLock { Events(rawValue: phantom_terminal_take(&$0.signal)) }
    }

    @MainActor
    fileprivate func detachSink() {
        state.withLock { state in
            state.sink = nil
            state.signal.running = false
            _ = phantom_terminal_take(&state.signal)
        }
    }

    private func publish(_ events: Events) {
        schedule(state.withLock { $0.publish(events) })
    }
