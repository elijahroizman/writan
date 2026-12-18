// Settings › AI agents, as main's AiSettings.tsx. Half B of the GPUI finish
// draws this page; the Settings window (settings.rs) calls it.
use super::*;

impl Workspace {
    pub fn settings_ai(&self, _cx: &Context<Self>) -> Div {
        div()
    }
}

impl Workspace {
    /// The first-run setup's AI agents step: each agent with its Connect
    /// button, as main's Setup.tsx AgentsStep.
    pub fn setup_agents(&self, _cx: &Context<Self>) -> Div {
        div()
            .text_color(tc().fg_muted)
            .child("Connect an agent in Settings › AI agents.")
    }
}
