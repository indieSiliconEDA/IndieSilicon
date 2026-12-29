//! IndieSilicon Studio desktop shell. A thin Tauri wrapper: every operation lives in
//! `indie-core` and runs in this process (ADR-001).

pub mod agent;
pub mod assistant;
pub mod commands;
pub mod crossprobe;
pub mod files;
pub mod flow;
pub mod flow_config;
pub mod home;
pub mod layout;
pub mod lsp;
pub mod onboarding;
pub mod ops;
pub mod optimization;
pub mod pty;
pub mod runs_dock;
pub mod schematic;
pub mod settings;
pub mod signoff;
pub mod status;
pub mod tapeout;
pub mod tests;
pub mod waveform;

#[cfg(test)]
mod csp_tests;
#[cfg(test)]
mod ipc_tests;

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(commands::AppState::default())
        .manage(onboarding::OnboardingState::default())
        // The updater needs the public signing key, which only the release workflow adds to the
        // config (docs/install.md), so development builds run without it.
        .setup(|app| {
            if let Ok(dir) = settings::config_dir(app.handle()) {
                assistant::init_app_agent(&dir);
            }
            if onboarding::updater_configured(app.handle()) {
                app.handle()
                    .plugin(tauri_plugin_updater::Builder::new().build())?;
            }
            Ok(())
        })
        .manage(agent::AgentState::default())
        .manage(assistant::AssistantState::default())
        .manage(waveform::WaveformState::default())
        .register_asynchronous_uri_scheme_protocol(waveform::SCHEME, waveform::handle)
        .manage(pty::PtyState::default())
        .manage(tests::TestsState::default())
        .manage(flow::FlowState::default())
        .manage(std::sync::Arc::new(tapeout::TapeoutState::default()))
        .manage(lsp::LspHost::default())
        // Closing the window stops the language server and its process tree (rule 6).
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::Destroyed) {
                tauri::Manager::state::<lsp::LspHost>(window).stop();
                tauri::Manager::state::<assistant::AssistantState>(window).close();
                tauri::Manager::state::<layout::LayoutState>(window).close();
            }
        })
        .manage(schematic::SchematicState::default())
        .manage(crossprobe::CrossprobeState::default())
        .manage(layout::LayoutState::default())
        .invoke_handler(tauri::generate_handler![
            commands::open_project,
            commands::engine_files_dir,
            tapeout::tt_status,
            tapeout::tt_prepare,
            tapeout::tt_apply,
            tapeout::tt_export,
            tapeout::tt_cancel,
            tapeout::tt_reveal,
            commands::new_project,
            commands::list_templates,
            commands::project_tree,
            commands::read_file,
            commands::write_file,
            commands::fs_create,
            commands::fs_rename,
            commands::fs_delete,
            commands::set_top_module,
            commands::missing_tops,
            commands::run_op,
            commands::cancel_op,
            commands::doctor,
            agent::agent_status,
            agent::agent_send,
            agent::agent_cancel,
            agent::agent_reset,
            agent::agent_preview,
            agent::agent_apply_edit,
            agent::agent_reject_edit,
            agent::agent_chats,
            agent::agent_open_chat,
            agent::agent_delete_chat,
            agent::agent_set_model,
            agent::agent_close,
            assistant::model_status,
            assistant::model_autostart,
            assistant::model_catalog,
            assistant::model_recommend,
            assistant::model_pull,
            assistant::model_pull_cancel,
            assistant::model_prepare,
            assistant::model_use,
            assistant::model_set_store,
            assistant::endpoint_key_set,
            assistant::assistant_open_link,
            assistant::guide_search,
            assistant::autopilot_start,
            assistant::autopilot_decide,
            assistant::autopilot_cancel,
            assistant::autopilot_readiness,
            waveform::waveform_open,
            waveform::waveform_find_signals,
            waveform::waveform_top_signals,
            pty::pty_profiles,
            pty::pty_spawn,
            pty::pty_write,
            pty::pty_resize,
            pty::pty_kill,
            pty::pty_kill_all,
            onboarding::onboarding_state_load,
            onboarding::onboarding_state_save,
            onboarding::onboarding_detect,
            onboarding::onboarding_cancel,
            onboarding::onboarding_tools_install,
            onboarding::onboarding_wsl_enable,
            onboarding::onboarding_setup_everything,
            onboarding::onboarding_drives,
            onboarding::onboarding_pdk_list,
            onboarding::onboarding_pdk_install,
            onboarding::onboarding_diagnostics,
            onboarding::update_check,
            onboarding::update_install,
            settings::settings_load,
            settings::settings_save,
            settings::settings_wsl_distros,
            settings::settings_doctor,
            settings::api_key_status,
            settings::api_key_set,
            settings::api_key_clear,
            tests::tests_list,
            tests::tests_run,
            tests::tests_run_sim,
            tests::tests_cancel,
            tests::coverage_latest,
            flow::flow_steps,
            flow::flow_pdks,
            flow::flow_set_pdk,
            flow::flow_clock,
            flow::flow_set_clock,
            flow::flow_run,
            flow::flow_cancel,
            flow::flow_runs,
            flow::flow_last,
            flow::flow_diff,
            optimization::optimization,
            flow_config::flow_config_vars,
            flow_config::flow_config_edit,
            flow_config::flow_config_check,
            signoff::signoff_collect,
            status::project_status,
            runs_dock::runs_list,
            runs_dock::run_log,
            home::recent_projects,
            home::recent_add,
            home::recent_remove,
            home::project_summary,
            home::community_share,
            lsp::lsp_start,
            lsp::lsp_send,
            lsp::lsp_stop,
            lsp::lsp_format,
            schematic::schematic_generate,
            schematic::schematic_cancel,
            crossprobe::crossprobe_build,
            crossprobe::crossprobe_cancel,
            crossprobe::crossprobe_status,
            crossprobe::crossprobe_find,
            crossprobe::crossprobe_resolve_path,
            crossprobe::crossprobe_connections,
            layout::layout_open,
            layout::layout_show_drc,
            layout::layout_show_path,
            layout::layout_events,
            layout::layout_status,
            layout::layout_cancel,
            layout::layout_close,
            layout::layout_thumbnail,
            layout::layout_view,
        ])
        .run(tauri::generate_context!())
        .expect("error while running IndieSilicon Studio");
}
