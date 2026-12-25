export const tools = [
  'run_desktop_task',
  'research_with_firecrawl',
  'inspect_screen',
  'recall_memory',
  'save_memory',
  'pause_or_stop_agent',
]

// The bridge can lose a reply even after dispatch. Never echo a transport
// exception, assume a permission was denied or retry a side effect.
export const missingToolReply = (name) => ({
  error:
    name === 'run_desktop_task' || name === 'inspect_screen'
      ? 'No desktop result came back. Check the screen, Activity and Desktop setup in Sparky before trying again.'
      : 'Tool stopped or unavailable',
})
