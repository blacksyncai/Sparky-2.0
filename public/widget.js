// Use pointer capture rather than a native drag region. A stationary click
// still activates the button and the text field stays selectable.
const controls =
  'button, input, textarea, select, option, a[href], label, summary, dialog, [contenteditable]:not([contenteditable="false"]), [role="button"], [role="option"], [role="listbox"], [role="menu"], [role="menuitem"], [role="slider"], [role="tab"]'

// Text the user may select, nearest explicit user-select wins. The body opts out.
function selectable(el, root) {
  for (let node = el; node && node !== root.parentElement; node = node.parentElement) {
    const style = getComputedStyle(node)
    const mode = style.webkitUserSelect || style.userSelect
    if (mode === 'text' || mode === 'all') return true
    if (mode === 'none') return false
  }
  return false
}

// A press on a scrollbar targets the scrolling element itself.
const onScrollbar = (el, e) =>
  (el.scrollHeight > el.clientHeight && e.offsetX >= el.clientLeft + el.clientWidth) ||
  (el.scrollWidth > el.clientWidth && e.offsetY >= el.clientTop + el.clientHeight)

// Marked handles move even though they are buttons. Elsewhere any empty surface
// moves the window, while controls, selectable text and scrollbars keep their own behavior.
function grabTarget(target, root, e) {
  if (!(target instanceof Element) || !root.contains(target)) return null
  const handle = target.closest('[data-grab]')
  if (handle) return handle
  if (target.closest(controls) || selectable(target, root) || onScrollbar(target, e)) return null
  return target
}

export function widgetGesture(root, send, onError) {
  let drag,
    pending,
    moving = false,
    suppress = false
  async function move() {
    if (moving) return
    moving = true
    try {
      while (pending) {
        const request = pending
        pending = null
        await send('move_widget', request)
      }
    } catch (e) {
      onError(e, true)
    } finally {
      moving = false
    }
  }
  root.addEventListener('pointerdown', (e) => {
    suppress = false
    if (e.button !== 0 || !e.isTrusted) return
    const handle = grabTarget(e.target, root, e)
    if (!handle) return
    handle.setPointerCapture(e.pointerId)
    drag = { id: e.pointerId, x: e.clientX, y: e.clientY, startX: e.screenX, startY: e.screenY }
  })
  root.addEventListener('pointermove', (e) => {
    if (!drag || drag.id !== e.pointerId || !(e.buttons & 1)) return
    if (!suppress && Math.hypot(e.screenX - drag.startX, e.screenY - drag.startY) < 4) return
    suppress = true
    root.classList.add('moving')
    pending = { x: drag.x, y: drag.y, done: false }
    move()
  })
  const finish = (e) => {
    if (drag?.id !== e.pointerId) return
    root.classList.remove('moving')
    if (suppress) {
      pending = { x: drag.x, y: drag.y, done: true }
      move()
    }
    drag = null
  }
  for (const event of ['pointerup', 'pointercancel', 'lostpointercapture'])
    root.addEventListener(event, finish)
  root.addEventListener(
    'click',
    (e) => {
      if (!suppress || !e.detail) return
      suppress = false
      e.preventDefault()
      e.stopImmediatePropagation()
    },
    true,
  )
}
