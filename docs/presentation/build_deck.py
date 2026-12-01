import json, sys
from pptx import Presentation
from pptx.dml.color import RGBColor
from pptx.enum.shapes import MSO_SHAPE, MSO_CONNECTOR
from pptx.enum.text import PP_ALIGN, MSO_ANCHOR
from pptx.util import Inches, Pt

facts = json.load(open(sys.argv[1]))
out = sys.argv[2]

INK, MUTED, ACCENT, GOOD, WARN = (RGBColor(0x1B, 0x1F, 0x24), RGBColor(0x5B, 0x64, 0x70),
                                  RGBColor(0x1F, 0x5F, 0xBF), RGBColor(0x1A, 0x7F, 0x4B), RGBColor(0xB4, 0x5F, 0x06))
PAPER, PANEL, TERM = RGBColor(0xFF, 0xFF, 0xFF), RGBColor(0xF2, 0xF5, 0xF9), RGBColor(0x12, 0x16, 0x1C)
SANS, MONO = "Helvetica Neue", "Menlo"

prs = Presentation()
prs.slide_width, prs.slide_height = Inches(13.333), Inches(7.5)
BLANK = prs.slide_layouts[6]


def text(slide, x, y, w, h, lines, size=20, color=INK, bold=False, font=SANS, align=PP_ALIGN.LEFT, anchor=MSO_ANCHOR.TOP, gap=6):
    box = slide.shapes.add_textbox(Inches(x), Inches(y), Inches(w), Inches(h))
    tf = box.text_frame
    tf.word_wrap = True
    tf.vertical_anchor = anchor
    for i, line in enumerate([lines] if isinstance(lines, str) else lines):
        p = tf.paragraphs[0] if i == 0 else tf.add_paragraph()
        p.alignment = align
        p.space_after = Pt(gap)
        runs = line if isinstance(line, list) else [(line, {})]
        for chunk, style in runs:
            r = p.add_run()
            r.text = chunk
            r.font.name = style.get("font", font)
            r.font.size = Pt(style.get("size", size))
            r.font.bold = style.get("bold", bold)
            r.font.color.rgb = style.get("color", color)
    return box


def panel(slide, x, y, w, h, fill=PANEL, line=None, shape=MSO_SHAPE.ROUNDED_RECTANGLE):
    s = slide.shapes.add_shape(shape, Inches(x), Inches(y), Inches(w), Inches(h))
    s.fill.solid()
    s.fill.fore_color.rgb = fill
    if line is None:
        s.line.fill.background()
    else:
        s.line.color.rgb = line
        s.line.width = Pt(1.5)
    if shape == MSO_SHAPE.ROUNDED_RECTANGLE:
        s.adjustments[0] = 0.06
    s.shadow.inherit = False
    return s


def arrow(slide, x1, y1, x2, y2, color=MUTED):
    c = slide.shapes.add_connector(MSO_CONNECTOR.STRAIGHT, Inches(x1), Inches(y1), Inches(x2), Inches(y2))
    c.line.color.rgb = color
    c.line.width = Pt(2)
    ln = c.line._get_or_add_ln()
    tail = ln.makeelement("{http://schemas.openxmlformats.org/drawingml/2006/main}tailEnd", {"type": "triangle"})
    ln.append(tail)


def slide(part, title, notes):
    s = prs.slides.add_slide(BLANK)
    text(s, 0.7, 0.45, 9, 0.4, part.upper(), size=13, color=ACCENT, bold=True)
    text(s, 0.7, 0.8, 12, 1.0, title, size=32, bold=True)
    s.notes_slide.notes_text_frame.text = notes
    return s


def b(t):
    return (t, {"bold": True})


# 1 Title
s = prs.slides.add_slide(BLANK)
panel(s, 0, 0, 13.333, 7.5, fill=TERM, shape=MSO_SHAPE.RECTANGLE)
text(s, 0.9, 1.5, 11.5, 0.5, f"TEAM {facts['team']}", size=16, color=RGBColor(0x8F, 0xB8, 0xF5), bold=True)
text(s, 0.9, 2.0, 11.5, 1.2, "harness-engineer", size=60, color=PAPER, bold=True)
text(s, 0.9, 3.3, 11.5, 1.2, "Shared memory for a team's coding agents, and a harness that improves itself", size=28, color=RGBColor(0xD5, 0xDC, 0xE6))
text(s, 0.9, 5.4, 11.5, 0.5, facts["authors"], size=20, color=PAPER)
text(s, 0.9, 5.9, 11.5, 0.5, "One thin server and a small app on each laptop. Claude Code and Codex both use it.", size=16, color=RGBColor(0x9A, 0xA5, 0xB4))
s.notes_slide.notes_text_frame.text = "30 s. harness-engineer gives every coding agent on a team the same long-term memory: one small server that both Claude Code and Codex search and write to. A small app on each laptop files what each session learned, and every night it proposes improvements to the agents' own instructions as pull requests."

# 2 Motivation
s = slide("Motivation", "Every agent session starts from zero", "45 s. My own memory pool for one repo: 171 notes, written by agents, trapped on one laptop for one agent. A teammate's agent, or Codex on the same laptop, re-learns each of them. Not solved because transcripts are local and private, and each vendor's memory only serves its own agent.")
panel(s, 0.7, 2.0, 5.7, 4.4)
text(s, 1.0, 2.2, 5.2, 0.5, "A real example", size=15, color=MUTED, bold=True)
text(s, 1.0, 2.7, 5.2, 1.2, "171", size=80, color=ACCENT, bold=True)
text(s, 1.0, 4.2, 5.2, 2.0, ["hard-won notes in one repo's agent memory.", "They live on one laptop, for one agent.", "Codex on the same machine can't see them."], size=18)
text(s, 6.9, 2.0, 5.8, 0.5, "Why it isn't solved", size=15, color=MUTED, bold=True)
text(s, 6.9, 2.5, 5.8, 4.0, [
    [b("Memory is per vendor. "), ("Claude's notes don't reach Codex, or a teammate.", {})],
    [b("Transcripts are private. "), ("They can't just be uploaded to a shared place.", {})],
    [b("More context isn't free. "), ("One study found context files add over 20% cost without generally raising success.", {})],
], size=19, gap=16)

# 3 Related work
s = slide("Related work", "Others improve one agent. None share across agents", "30 s. Devin and Letta improve their own agent. Stash and MemPalace store memories but don't feed the harness. Anthropic's Dreams dedupes a memory store but is memory only. The gap: a team store both agents use, with facts that are replaced, not overwritten.")
rows = [("Devin, Letta Code", "Rewrite their own skills and prompts", "Only for their own agent"),
        ("Cursor Bugbot", "Rules that learn from reactions", "Code review only"),
        ("Stash, MemPalace", "Capture sessions into a memory store", "Don't close the loop to the harness"),
        ("Anthropic Dreams", "Dedupes a memory store from transcripts", "Memory only; transcripts leave the laptop")]
text(s, 0.7, 1.95, 3.4, 0.4, "Tool", size=14, color=MUTED, bold=True)
text(s, 4.2, 1.95, 4.3, 0.4, "Does well", size=14, color=MUTED, bold=True)
text(s, 8.7, 1.95, 4.0, 0.4, "Falls short", size=14, color=MUTED, bold=True)
for i, (a, good, short) in enumerate(rows):
    y = 2.4 + i * 0.85
    panel(s, 0.7, y, 12.0, 0.72)
    text(s, 0.9, y + 0.14, 3.2, 0.5, a, size=18, bold=True)
    text(s, 4.2, y + 0.14, 4.3, 0.5, good, size=17)
    text(s, 8.7, y + 0.14, 3.9, 0.5, short, size=17, color=WARN)
text(s, 0.7, 6.05, 12, 0.8, [[b("The gap: "), ("one reviewable team memory that Claude Code and Codex both use, where raw transcripts never leave the laptop.", {})]], size=19)

# 4 Design
s = slide("Design", "Smart laptops, one thin server", "1 min. Each laptop: a session-start hook injects a small wake-up note, and five MCP tools let the agent search, get, write, update, archive. The server is Rust on one small AWS machine with Postgres and pgvector: keyword plus meaning search merged by rank, one visibility rule, revisions on every edit, supersede instead of overwrite. The server makes no model calls and never sees a transcript.")
panel(s, 0.7, 2.0, 3.6, 3.9, fill=PAPER, line=ACCENT)
text(s, 0.9, 2.1, 3.2, 0.4, "Each teammate's laptop", size=15, color=ACCENT, bold=True)
for i, t in enumerate(["Claude Code", "Codex"]):
    panel(s, 1.0, 2.65 + i * 0.8, 3.0, 0.62)
    text(s, 1.0, 2.65 + i * 0.8, 3.0, 0.62, t, size=18, bold=True, align=PP_ALIGN.CENTER, anchor=MSO_ANCHOR.MIDDLE)
text(s, 0.95, 4.35, 3.2, 1.5, [[b("harness"), (" CLI", {})], "setup · doctor · init · import", "session-start hook (3 s, never blocks)"], size=14, gap=3)
panel(s, 5.3, 2.0, 3.9, 3.9, fill=PAPER, line=GOOD)
text(s, 5.5, 2.1, 3.5, 0.4, "Thin server (Rust, AWS)", size=15, color=GOOD, bold=True)
text(s, 5.5, 2.6, 3.6, 3.2, ["5 MCP tools: search, get, write, update, archive", "Keyword + meaning search, merged by rank (RRF)", "Wake-up note, 3,200 characters max", "One visibility rule; revisions; supersede, not overwrite", [b("No model calls. No transcripts."), ("", {})]], size=15, gap=7)
panel(s, 10.2, 2.0, 2.5, 3.9, fill=PAPER, line=MUTED)
text(s, 10.35, 2.1, 2.3, 0.4, "Storage", size=15, color=MUTED, bold=True)
text(s, 10.35, 2.6, 2.3, 3.0, ["Postgres + pgvector (Supabase)", "Voyage embeddings, 1024-d", "Access log of what agents saw"], size=15, gap=9)
arrow(s, 4.3, 3.2, 5.3, 3.2); text(s, 4.25, 2.75, 1.1, 0.4, "MCP", size=12, color=MUTED, align=PP_ALIGN.CENTER)
arrow(s, 5.3, 4.5, 4.3, 4.5); text(s, 4.25, 4.55, 1.1, 0.4, "wake-up", size=12, color=MUTED, align=PP_ALIGN.CENTER)
arrow(s, 9.2, 3.9, 10.2, 3.9)
text(s, 0.7, 6.15, 12, 0.6, facts["design_footer"], size=15, color=MUTED)

# 5 Results
s = slide("Results", facts["results_title"], facts["results_notes"])
text(s, 0.7, 1.85, 12, 0.5, facts["results_setup"], size=16, color=MUTED)
for i, ex in enumerate(facts["experiments"]):
    x = 0.7 + i * 6.15
    panel(s, x, 2.55, 5.95, 3.55)
    text(s, x + 0.25, 2.65, 5.5, 0.4, ex["title"], size=18, bold=True)
    text(s, x + 0.25, 3.05, 5.5, 0.6, ex["what"], size=13, color=MUTED)
    for j, (label, (k, n), col) in enumerate([("Without memory", ex["without"], MUTED), ("With team memory", ex["with"], GOOD)]):
        y = 3.85 + j * 1.05
        text(s, x + 0.25, y, 2.2, 0.4, label, size=14, bold=True, color=col)
        panel(s, x + 0.25, y + 0.4, 4.0, 0.42, fill=RGBColor(0xDD, 0xE3, 0xEA))
        if k:
            panel(s, x + 0.25, y + 0.4, 4.0 * k / n, 0.42, fill=col)
        text(s, x + 4.4, y + 0.22, 1.4, 0.6, f"{k}/{n}", size=26, bold=True, color=col)
text(s, 0.7, 6.25, 12, 0.5, facts["results_footer"], size=14, color=MUTED)

# 6 Demo
s = slide("Results · demo", "Demo: one agent learns it, the other knows it", "45 s. Play the video or run it live with: bash ~/Downloads/harness-demo.sh. Claude Code saves a fact. A brand-new Codex session is asked in different words, finds it, and names the memory it used.")
here = __import__("pathlib").Path(__file__).parent
s.shapes.add_movie(str(here / facts["video"]), Inches(1.9), Inches(1.75), Inches(9.5), Inches(5.34), poster_frame_image=str(here / facts["poster"]), mime_type="video/mp4")
text(s, 0.7, 7.08, 12, 0.35, facts["demo_caption"], size=12, color=MUTED, align=PP_ALIGN.CENTER)

# 7 Takeaways
s = slide("Takeaways", "What worked, what didn't, what I learned", "30 s. Worked: two different agents share one memory, the laptop app files lessons with nobody asking, and the nightly lane opens pull requests with evidence and even merged a safe one. Limits: the agent may only remove stale instructions by itself, because it failed one safety test for adding rules. Learned: what the agent knows matters as much as the model, and only real runs and outside review found the real bugs.")
cols = [("Worked", GOOD, facts["worked"]), ("Limits", WARN, facts["didnt"]), ("Learned", ACCENT, facts["learned"])]
for i, (head, col, items) in enumerate(cols):
    x = 0.7 + i * 4.1
    panel(s, x, 2.0, 3.9, 4.6)
    text(s, x + 0.25, 2.15, 3.4, 0.4, head, size=17, color=col, bold=True)
    text(s, x + 0.25, 2.7, 3.45, 3.8, items, size=15, gap=11)

# 8 Next
s = slide("What's next", "All four parts run today. Next: a real team", "15 s. Everything here runs today: the shared memory server, the laptop app, the nightly lane and the menu-bar app. Next I want to put it in front of a real team, and measure it on their ordinary work.")
steps = facts["next"]
for i, (n, head, body, state) in enumerate(steps):
    x = 0.7 + i * 3.05
    done = state.startswith("Live")
    panel(s, x, 2.3, 2.85, 3.3, fill=PAPER, line=GOOD if done else MUTED)
    text(s, x + 0.2, 2.4, 2.5, 0.4, n, size=14, color=GOOD if done else MUTED, bold=True)
    text(s, x + 0.2, 2.8, 2.5, 0.8, head, size=18, bold=True)
    text(s, x + 0.2, 3.7, 2.5, 1.3, body, size=14, color=MUTED)
    text(s, x + 0.2, 5.05, 2.5, 0.4, state, size=13, color=GOOD if done else WARN, bold=True)
text(s, 0.7, 6.0, 12, 0.6, "Yes, I'm keeping it: next I roll it out to teammates and measure it on their everyday work.", size=17)

prs.save(out)
print("saved", out, "slides:", len(prs.slides))
