import './code.css'

// The demos only emit a small, fixed vocabulary. Keep everything, including the
// visitor's text, as React text nodes so it can be selected and copied safely.
const tokens = /('(?:\\.|[^'\\])*'|"(?:\\.|[^"\\])*"|<\/?[\w-]+|\b(?:export|import|from|const|function|return|type|class|className|style)\b|\b[A-Z]\w+\b|[\w-]+(?=:)|#[\da-fA-F]{3,8}\b|\b\d+(?:\.\d+)?(?:px|rem|em|%|cqw)?)/g

function syntax(line: string) {
  return line.split(tokens).map((part, i) => {
    if (i % 2 === 0) return part
    const type = /^['"#]/.test(part) ? 'string'
      : /^\d/.test(part) ? 'number'
      : /^(export|import|from|return|function|const)$/.test(part) ? 'keyword'
      : /^[A-Z<]/.test(part) ? 'tag'
      : 'property'
    return <span key={i} data-token={type}>{part}</span>
  })
}

function property(line: string, label: string) {
  if (line.trim() === label || line.trim() === `{${JSON.stringify(label)}}`) return 'label'
  if (/background|bg-\[/.test(line)) return 'color'
  if (/borderRadius|border-radius|rounded-\[/.test(line)) return 'radius'
}

export function SourceCode({ text, label, numbered = false }: { text: string; label?: string; numbered?: boolean }) {
  const lines = text.split('\n')
  return (
    <pre tabIndex={0} className="source-code" data-numbered={numbered}>
      <code>{lines.map((line, index) => {
        const field = label && property(line, label)
        return (
          <span key={index} className="source-row" data-property={field}>
            {field === 'label' ? line : syntax(line)}{index < lines.length - 1 && '\n'}
          </span>
        )
      })}</code>
    </pre>
  )
}

export function Command({ text }: { text: string }) {
  return (
    <code className="command-line">{text.split(' ').map((word, i) => (
      <span key={i} data-token={!i ? 'tag' : word.startsWith('--') ? 'keyword' : word.includes('/') ? 'string' : undefined}>
        {i ? ' ' : ''}{word}
      </span>
    ))}</code>
  )
}
