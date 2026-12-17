// Appended to the pinned LocalProcess.swift. The Rust service is the parent
// and sole reader of the PTY. Keep SwiftTerm's existing IO parser, writer,
// paste checks, foreground-process sampling and window-size implementation.
#if os(macOS) && !SWIFTTERM_EMBEDDED
extension LocalProcess {
    /// The borrowed read runs under the session lock. It must not reenter
    /// LocalProcess or retain the pointer beyond the call.
    public func observePhantomOutput(_ read: @escaping @Sendable (UnsafeBufferPointer<UInt8>, Int32) -> Void) {
        session.withLock { $0.phantomRead = read }
    }

    public func awaitPhantomShell() {
        session.withLock { $0.phantomInput = [] }
    }

    public func endPhantomShell() {
        session.withLock { state in
            guard state.phantomOutput >= 0 else { return }
            // Only an explicit tab close sends stop. Losing the stream detaches.
            var stop: UInt8 = 83
            _ = Darwin.write(state.phantomOutput, &stop, 1)
        }
    }

    public func attachPhantomShell(pid: pid_t, master: Int32, output: Int32, replay: Int) {
        let channel = DispatchIO(type: .stream, fileDescriptor: master, queue: writeQueue) { _ in
            Darwin.close(master)
        }
        let pipeline = TerminalIOPipeline(fd: output, delegate: self, prepareDescriptor: preparePipelineDescriptor)
        session.withLock { state in
            state.generation &+= 1
            state.phase = .running
            state.shellPid = pid
            state.childfd = master
            state.phantomOutput = output
            state.phantomReplay = replay
            state.writeChannel = channel
            state.pipeline = pipeline
        }
        var size = delegateReference.withLock { $0.value }?.getWindowSize() ?? winsize()
        _ = updateWindowSize(&size)
        pipeline.start()
        flushPhantomInput()
    }

    public func flushPhantomInput() {
        let pending = session.withLock { state in
            defer { state.phantomInput = nil }
            return state.phantomInput
        }
        if let pending, !pending.isEmpty { send(data: pending[...]) }
    }
}
#endif
