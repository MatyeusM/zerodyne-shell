// Repeating poll timer with a phase offset, for independent pollers that
// must not fire in lockstep. Plain Timers started together with the same
// interval stay synchronized forever, so every poller burst lands in the
// same millisecond; giving each poller a distinct `phase` spreads the
// bursts evenly across the interval instead.
//
//   PolledTimer {
//     interval: 5000
//     phase: 1700 // first tick after 1700ms, then every interval
//     running: true
//     onTriggered: root.refresh()
//   }
//
// `phase: 0` (the default) is a plain repeating Timer: first tick one
// interval after start. An immediate first refresh, if wanted, stays the
// caller's job (e.g. Component.onCompleted).

import QtQuick

Item {
  id: root

  // Repeat period once the phase delay has elapsed.
  property int interval: 5000
  // Delay before the first tick, then `interval` repeats. Keep phases of
  // same-interval pollers distinct so their ticks never coincide.
  property int phase: 0
  property bool running: false

  signal triggered

  function start() {
    delayTimer.stop()
    tickTimer.stop()
    root.running = true
    if (root.phase > 0) {
      delayTimer.interval = root.phase
      delayTimer.start()
    } else {
      tickTimer.interval = root.interval
      tickTimer.start()
    }
  }
  function stop() {
    delayTimer.stop()
    tickTimer.stop()
    root.running = false
  }

  onRunningChanged: {
    if (root.running)
      root.start()
    else
      root.stop()
  }
  Component.onCompleted: {
    if (root.running)
      root.start()
  }

  Timer {
    id: delayTimer

    repeat: false

    onTriggered: {
      tickTimer.interval = root.interval
      tickTimer.start()
      root.triggered()
    }
  }
  Timer {
    id: tickTimer

    repeat: true

    onTriggered: root.triggered()
  }
}
