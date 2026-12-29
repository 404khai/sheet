import { useId, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from 'react'
import { playSound } from './sounds'
import { Icon } from './icons'
import './picker.css'

type PickerProps<T extends string> = {
  label: string
  className: string
  options: readonly T[]
  value: T
  onChange: (item: T) => void
  /** `chosen` is the one on the button, not in the list. */
  icon?: (item: T, chosen?: boolean) => ReactNode
  displayValue?: string
}

export function Picker<T extends string>({ label, className, options, value, onChange, icon, displayValue }: PickerProps<T>) {
  const id = useId()
  const trigger = useRef<HTMLButtonElement>(null)
  const list = useRef<HTMLUListElement>(null)
  const search = useRef({ text: '', time: 0 })
  const [open, setOpen] = useState(false)
  const [highlight, setHighlight] = useState(0)

  useLayoutEffect(() => {
    const menu = list.current
    const button = trigger.current
    if (!open || !menu || !button) return
    button.focus({ preventScroll: true })
    const place = () => {
      const box = button.getBoundingClientRect()
      const below = window.innerHeight - box.bottom - 18
      const above = box.top - 18
      const up = below < menu.scrollHeight && above > below
      menu.dataset.side = up ? 'above' : 'below'
      menu.style.maxHeight = `${up ? above : below}px`
      menu.style.left = `${Math.max(10, Math.min(box.left, window.innerWidth - menu.offsetWidth - 10))}px`
      menu.style.top = `${up ? box.top - menu.offsetHeight - 7 : box.bottom + 7}px`
    }
    const close = () => menu.hidePopover()
    const frame = requestAnimationFrame(() => {
      place()
      window.addEventListener('scroll', close, { passive: true })
    })
    window.addEventListener('resize', place)
    return () => {
      cancelAnimationFrame(frame)
      window.removeEventListener('resize', place)
      window.removeEventListener('scroll', close)
    }
  }, [open])

  useLayoutEffect(() => {
    if (!open) return
    const frame = requestAnimationFrame(() => {
      list.current?.children[highlight]?.scrollIntoView({ block: 'nearest', behavior: 'instant' })
    })
    return () => cancelAnimationFrame(frame)
  }, [open, highlight])

  function choose(option: T) {
    playSound('select')
    onChange(option)
    list.current?.hidePopover()
    trigger.current?.focus({ preventScroll: true })
  }

  function keyDown(event: KeyboardEvent<HTMLButtonElement>) {
    if (event.metaKey || event.ctrlKey) return
    const menu = list.current
    if (!menu) return
    const key = event.key
    if (key === 'Tab') {
      if (open) menu.hidePopover()
      return
    }
    if (open && key === 'Escape') {
      event.stopPropagation()
      playSound('close')
      menu.hidePopover()
    } else if (open && (key === 'Enter' || key === ' ')) {
      choose(options[highlight])
    } else if (key === 'ArrowDown' || key === 'ArrowUp') {
      if (!open) menu.showPopover()
      else setHighlight((highlight + (key === 'ArrowDown' ? 1 : -1) + options.length) % options.length)
    } else if (key === 'Home' || key === 'End') {
      if (!open) menu.showPopover()
      setHighlight(key === 'Home' ? 0 : options.length - 1)
    } else if (key.length === 1 && key !== ' ') {
      const previous = search.current
      const text = (event.timeStamp - previous.time < 600 ? previous.text : '') + key.toLowerCase()
      search.current = { text, time: event.timeStamp }
      const next = options.findIndex((name) => name.toLowerCase().startsWith(text))
      if (next >= 0) {
        if (!open) menu.showPopover()
        setHighlight(next)
      }
    } else return
    event.preventDefault()
  }

  return (
    <>
      <button
        ref={trigger}
        type="button"
        className={`picker ${className}`}
        role="combobox"
        popoverTarget={id}
        aria-label={label}
        aria-expanded={open}
        aria-controls={id}
        aria-activedescendant={open ? `${id}-${highlight}` : undefined}
        value={value}
        onKeyDown={keyDown}
      >
        {icon?.(value, true)}{displayValue ?? value}
        <Icon name="down" />
      </button>
      <ul
        id={id}
        ref={list}
        popover="auto"
        role="listbox"
        aria-label={label}
        className="picker-list"
        onBeforeToggle={(event) => {
          const opening = event.newState === 'open'
          if (opening) playSound('open')
          setOpen(opening)
          if (opening) setHighlight(options.indexOf(value))
          else search.current.text = ''
        }}
      >
        {options.map((item, index) => (
          <li
            key={item}
            id={`${id}-${index}`}
            role="option"
            aria-selected={item === value}
            data-highlighted={index === highlight}
            onMouseDown={(event) => event.preventDefault()}
            onPointerMove={(event) => { if (event.pointerType === 'mouse') setHighlight(index) }}
            onClick={() => choose(item)}
          >
            {icon?.(item)}{item}
            {item === value && <Icon name="check" />}
          </li>
        ))}
      </ul>
    </>
  )
}
