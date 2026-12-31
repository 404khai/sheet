import figma from '../../../docs/images/home-figma-dark.png'
import paper from '../../../docs/images/paper-text.png'
import mcp from '../../../docs/images/agents-stdio.png'
import git from '../../../docs/images/git-compare.png'
import { RELEASES, REPO } from './download'
import { guides, type GuideId } from './pages'

const docs = `${REPO}/blob/main/docs`
const imports = `${docs}/workflows.md#import-designs-and-html`

export const articles = {
  figma: {
    title: 'Free, open-source Figma alternative for offline UI design | Sheet',
    heading: 'An open-source Figma alternative for offline design',
    description: 'Open .fig files on Linux, macOS or Windows with Sheet. See how Figma auto layout, components and text import, and when to keep a shared file in Figma.',
    intro: 'Sheet is a free desktop UI design tool for Linux, macOS and Windows. Open a local .fig file without a Sheet account, edit the layout with CSS and commit the design alongside your code.',
    image: { src: figma, width: 1120, height: 660, alt: 'Sheet’s Figma import window with a file picker, design URL and access token fields.' },
    caption: 'Choose a local file at the bottom left, or enter a Figma link and a read token.',
    body: <>
      <h2>Is Sheet better than Figma for your team?</h2>
      <p>Choose Sheet if you need a native Linux editor, work offline or want to review design changes in a Git pull request. Sheet’s editor is <a href={`${REPO}/blob/main/LICENSE`}>MIT licensed</a>. You can use it without buying seats or connecting an AI agent.</p>
      <p>Keep a project in <a href="https://www.figma.com/design/">Figma</a> if your team needs to edit the same cloud file and use its existing shared libraries. A Sheet import creates an independent copy. Edits in Sheet won’t update the original Figma file.</p>
      <h2>How to open a .fig file without a token</h2>
      <ol>
        <li>Save a local copy of the design in Figma. Keep the original as a reference.</li>
        <li>On Sheet’s Home screen, choose <strong>Import → Figma → Choose .fig file…</strong> and select the file. To add it to an open design, drop it on the canvas.</li>
        <li>Open <strong>Export</strong> and read the import report. Resize a frame and check the text, gaps and image fills against the original.</li>
      </ol>
      <p>For just a few layers, copy and paste from Figma. If pictures are missing, try the local file. To import a design or layer URL instead, use a <a href="https://developers.figma.com/docs/rest-api/personal-access-tokens/">Figma personal access token</a> with <code>file_content:read</code> access.</p>
      <h2>What stays editable?</h2>
      <p>Pages remain separate. Text stays editable, vectors become SVG and supported auto layout becomes CSS flexbox. Sheet preserves supported component links and variable modes. Some layouts, including grids, can arrive with fixed positions.</p>
      <p>Try one representative screen before moving a library. Change a component label to a longer word and narrow its parent frame. If the label overlaps its neighbour, check the import report for fixed positions and adjust the layout in Sheet.</p>
      <p><a href={imports}>Figma import details</a> · <a href="/#compare">Compare plans and desktop apps</a> · <a href={guides.git.path}>Review the design in Git</a></p>
    </>,
  },
  paper: {
    title: 'Open-source Paper alternative for local design and MCP | Sheet',
    heading: 'A Paper alternative for local files and AI agents',
    description: 'Compare Sheet with Paper.design for MCP, collaboration and local storage. Import a public Paper link or paste selected layers into an editable Sheet design.',
    intro: 'Sheet is a free, open-source alternative to Paper.design. Both tools let AI agents edit designs through MCP. Sheet keeps the design on your computer and lets you version it in Git.',
    image: { src: paper, width: 1600, height: 940, alt: 'A Radio Hall ticket imported from Paper into Sheet, with the Studio 7 text layer selected.' },
    caption: 'The imported Studio 7 label has its own text, type and colour controls.',
    body: <>
      <h2>Is Sheet better than Paper for AI design?</h2>
      <p>For frequent local edits, Sheet’s built-in MCP server has no per-week tool quota. Your agent or model provider may still charge for use. You can also edit layers, CSS and prototypes entirely by hand.</p>
      <p>Paper is a good fit when teammates need a shared online workspace or a cloud agent needs to reach files while your computer is off. <a href="https://paper.design/pricing">Paper’s free plan</a> includes unlimited editors and 100 MCP tool calls a week. See <a href="https://paper.design/docs/mcp">Paper’s MCP options</a> and <a href={guides.mcp.path}>Sheet’s local setup</a>.</p>
      <h2>How to import a Paper.design file</h2>
      <ol>
        <li>For a public file, copy its <code>app.paper.design/file/…</code> link. For private work, keep the file private and copy the layers you need instead.</li>
        <li>On Sheet’s desktop Home screen, choose <strong>Import → Paper</strong>, paste the public link and select <strong>Import</strong>. Even a link to a selection brings in every page. For copied layers, paste directly onto an open canvas.</li>
        <li>Check <strong>Export</strong> for import notes. Sheet saves pictures with the design. Replace any image it couldn’t retrieve with a local copy.</li>
      </ol>
      <h2>Do components stay linked?</h2>
      <p>Paper components become editable layers. If you have twenty copies of a button, changing one won’t update the other nineteen. Rebuild the button as a Sheet component and place linked instances wherever you need shared changes.</p>
      <p>The import is a one-time copy. For a quick test, paste a small group containing text, a vector and a colour token. Edit the text and check the variable before importing the whole file.</p>
      <p><a href={imports}>Paper import details</a> · <a href="/#tools">Try Sheet’s design tools</a> · <a href={guides.git.path}>Save designs in a repository</a></p>
    </>,
  },
  mcp: {
    title: 'Local design MCP server for Claude Code and Codex | Sheet',
    heading: 'Design with AI agents using Sheet’s MCP server',
    description: 'Set up Sheet’s local design MCP server for Claude Code, Codex or VS Code. Choose HTTP or stdio, test your first edit and review changes on the canvas.',
    intro: 'Sheet includes a local Model Context Protocol (MCP) server. It lets Claude Code, Codex and other compatible agents read and edit the same UI layers you see in the desktop app.',
    image: { src: mcp, width: 680, height: 580, alt: 'Sheet Dev’s Agents settings with Stdio selected and setup controls beside Claude Code, Codex and VS Code.' },
    caption: 'Settings → Agents in the development build. The standard release uses the server name “sheet”.',
    body: <>
      <h2>Which connection should I use?</h2>
      <p><strong>HTTP</strong> shows the agent’s presence on your canvas. The desktop release listens on <code>http://127.0.0.1:4100/mcp</code>. If you want HTTP to keep working after you quit, leave the background server enabled and your computer awake.</p>
      <p><strong>Stdio</strong> lets your agent start the bundled server on demand. Use this when you want to close Sheet and turn off background access. Both connections work with the same local design library.</p>
      <h2>Set up Claude Code or Codex</h2>
      <ol>
        <li>Open <strong>Settings → Agents</strong> in Sheet and choose <strong>HTTP endpoint</strong> or <strong>Stdio</strong>.</li>
        <li>Click <strong>Set up</strong> beside your agent. If it’s already connected, choose <strong>Use HTTP</strong> or <strong>Use stdio</strong> to switch.</li>
        <li>Restart the agent or refresh its tools. Click <strong>Check configuration</strong> in Sheet if the tools don’t appear.</li>
      </ol>
      <h2>Try a single change</h2>
      <p>Create a test design named “Checkout” and draw a frame with a button labelled “Pay”. Give the agent this prompt.</p>
      <blockquote>In Sheet, find the Checkout design. Change the Pay button label to “Continue to payment”. Keep the existing colour and spacing. Show me the updated frame.</blockquote>
      <p>Inspect the text layer and undo the edit in Sheet. For a larger change, <a href={guides.git.path}>commit the starting design in Git</a> first so you can compare frames later.</p>
      <p>Connect only agents you trust with your design library. The server runs locally, but your agent may send design content to its model provider. The provider’s fees and usage limits still apply.</p>
      <p><a href="/#agents">See setup commands for each agent</a> · <a href={`${docs}/mcp-and-agents.md`}>MCP configuration reference</a></p>
    </>,
  },
  git: {
    title: 'Git for designers | Version control for UI designs in Sheet',
    heading: 'Git version control for UI designs',
    description: 'Track editable design files with your code in Git. Learn how to save a Sheet project, review visual diffs, switch branches and restore an earlier design.',
    intro: 'Sheet saves a project’s designs as readable files inside your repository. Commit them with the code they describe. Open History in Sheet to see how a screen changed between commits.',
    image: { src: git, width: 2360, height: 1480, alt: 'Sheet comparing a checkout screen across Git revisions, with a blue payment button before and an orange one after.' },
    caption: 'One shared colour edit affects two frames. The arrows move between them.',
    body: <>
      <h2>Make your first design commit</h2>
      <ol>
        <li>On Home, choose <strong>Open Folder…</strong> and select an existing Git repository. Create a design in that project. To move an existing one, use its <strong>… → Add to</strong> menu.</li>
        <li>Draw a checkout screen, save it and inspect <code>designs/</code> in your Git client. You’ll find one folder per design, a file for each top-level frame, shared styles and the images the design uses.</li>
        <li>Review the files, stage the design folder and commit it with your Git client. Sheet saves edits automatically. You decide what to commit and when to push.</li>
      </ol>
      <h2>Review a change before you commit</h2>
      <p>Change a shared button colour, then open <strong>History</strong>. Use the split view on the first row to compare your working design with the last commit. Step through each affected frame to check whether the new colour also reached the confirmation screen.</p>
      <p>To try a variation on a branch, use the branch menu at the top of the editor. Switching branches changes the entire checkout, including your code. Changes to different top-level frames often merge independently because each frame has its own file.</p>
      <h2>How can I restore an earlier design?</h2>
      <p>Choose a commit in History and select <strong>Restore</strong>. This restores the whole design as an uncommitted change. If you had unsaved project edits, Sheet keeps a separate copy in your Library. Review the result in Git before you commit it.</p>
      <p>Library-only designs have undo. To get commit history, move the design to a project in a Git repository and make the first commit.</p>
      <p><a href={`${docs}/projects.md`}>Project file layout</a> · <a href={`${docs}/git.md`}>Visual review and conflict resolution</a> · <a href="/#git">Try the history demo</a></p>
    </>,
  },
}

export function Guide({ id }: { id: GuideId }) {
  const { heading, intro, image, caption, body } = articles[id]
  return (
    <div className="guide">
      <header>
        <a className="brand" href="/"><img src="/sheet.png?v=kit" width="36" height="36" alt="" />Sheet</a>
        <a className="small-download" href={`${RELEASES}/latest`}>Download Sheet</a>
      </header>
      <main>
        <article>
          <nav aria-label="Breadcrumb"><a href="/">Sheet</a> / {guides[id].label}</nav>
          <h1>{heading}</h1>
          <p className="guide-intro">{intro}</p>
          <figure>
            <a href={image.src}><img {...image} /></a>
            <figcaption>{caption}</figcaption>
          </figure>
          {body}
        </article>
      </main>
      <footer>
        <a className="button primary" href="/#demo">Try the interactive demo</a>
        <nav className="guide-links" aria-label="More Sheet guides">
          {Object.values(guides).filter(guide => guide !== guides[id]).map(({ path, label }) => (
            <a key={path} href={path}>{label}</a>
          ))}
        </nav>
      </footer>
    </div>
  )
}
