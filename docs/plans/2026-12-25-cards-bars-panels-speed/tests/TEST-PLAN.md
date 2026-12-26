# Test plan

Built from the Tests sections of the sub-plans, which hold inputs and expected values. Owner checks are collected in MANUAL-CHECKS.md by SP-47.

| Requirement (SPEC.md §) | Verify | Test name | Red | Sub-plan |
|---|---|---|---|---|
| R-G1 | test | `a_done_step_is_a_ghost_session_that_never_skips_permissions` | fails | SP-33 |
| R-G1 | test | `the_step_settings_repeat_nothing_of_the_user_source` | fails | SP-33 |
| R-G1 | test | `the_users_own_memory_is_not_excluded` | fails | SP-33 |
| R-G1 | owner check | - | - | SP-33, SP-47 |
| R-C1 | test | `every_broken_rule_is_reported_at_once` | fails | SP-37 |
| R-C1 | test | `an_unknown_key_is_refused` | fails | SP-37 |
| R-C1 | test | `only_a_headline_is_required` | fails | SP-37 |
| R-C1 | test | `a_result_line_updates_only_an_open_card` | fails | SP-37 |
| R-C1 | test | `a_full_result_makes_one_card` | fails | SP-38 |
| R-C1 | test | `a_partial_result_keeps_its_outcome` | fails | SP-38 |
| R-C1 | test | `an_invalid_result_is_refused_with_every_rule` | fails | SP-38 |
| R-C1 | test | `check_writes_nothing` | fails | SP-38 |
| R-C1 | test | `a_second_hand_in_replaces_the_first` | fails | SP-38 |
| R-C1 | test | `outside_a_session_it_is_refused` | fails | SP-38 |
| R-C1 | test | `every_primer_says_to_hand_in_a_result` | fails | SP-38 |
| R-C2 | test | `figures_come_from_the_records` | fails | SP-39 |
| R-C2 | test | `an_unpriced_model_leaves_cost_out` | fails | SP-39 |
| R-C2 | test | `a_stored_off_wins_but_a_hand_in_shows` | fails | SP-39 |
| R-C2 | test | `an_automatic_join_keeps_what_was_handed_in` | fails | SP-39 |
| R-C3 | test | `an_old_summary_command_loads_and_is_kept` | fails | SP-19 |
| R-C3 | test | `kiln_has_no_catchup_command` | fails | SP-19 |
| R-C4 | test | `an_ended_sessions_question_passes` | fails | SP-41 |
| R-C4 | test | `a_closed_ticket_passes_a_live_sessions_question` | fails | SP-41 |
| R-C4 | test | `a_restorable_or_waited_on_card_stays` | fails | SP-41 |
| R-C4 | test | `other_cards_stay` | fails | SP-41 |
| R-C4 | test | `a_second_pass_changes_nothing` | fails | SP-41 |
| R-C4 | test | `claude_tabs_with_a_transcript_are_restorable` | fails | SP-41 |
| R-C4 | test | `a_passed_card_shows_the_answer_and_why` | fails | SP-41 |
| R-C5 | test | `a_card_sits_at_the_lowest_ticket_holding_all_work` | fails | SP-39 |
| R-C5 | test | `scratch_gets_a_card_only_with_changes_or_a_result` | fails | SP-39 |
| R-C5 | test | `unrelated_tickets_share_the_cost_once` | fails | SP-39 |
| R-C5 | test | `later_work_joins_until_got_it` | fails | SP-39 |
| R-C5 | test | `a_deleted_ticket_falls_back` | fails | SP-39 |
| R-C6 | test | `the_first_finished_part_makes_the_card` | fails | SP-40 |
| R-C6 | test | `a_failed_part_makes_it_count_at_once` | fails | SP-40 |
| R-C6 | test | `a_stopped_tree_counts` | fails | SP-40 |
| R-C6 | test | `a_second_update_changes_nothing` | fails | SP-40 |
| R-C6 | test | `two_parts_at_once_share_one_card` | fails | SP-40 |
| R-C6 | test | `got_it_does_not_bring_old_parts_back` | fails | SP-40 |
| R-C6 | test | `a_lone_ticket_has_one_card` | fails | SP-40 |
| R-C6 | test | `a_part_without_a_hand_in_tells_the_report` | fails | SP-40 |
| R-C6 | test | `an_unfinished_tree_card_is_not_counted` | fails | SP-40 |
| R-C7 | test | `parts_come_failed_then_open_then_done` | fails | SP-42 |
| R-C7 | test | `a_tree_says_how_far_it_is` | fails | SP-42 |
| R-C7 | test | `one_part_is_unfolded_at_a_time` | fails | SP-42 |
| R-C7 | owner check | - | - | SP-42, SP-46, SP-47 |
| R-G2 | test | `committed_hooks_in_settings_or_a_skill_run_without_a_card` | fails | SP-33 |
| R-G2 | test | `a_changed_claude_folder_is_not_loaded_but_the_step_runs` | fails | SP-33 |
| R-G2 | test | `a_run_that_changes_a_hook_says_so` | fails | SP-33 |
| R-G2 | test | `a_takeover_is_refused_for_changed_claude_files_not_for_committed_hooks` | fails | SP-33 |
| R-U1 | test | `a_worktree_counts_for_its_main_checkout` | fails | SP-31 |
| R-U1 | test | `work_outside_a_repository_is_one_row` | fails | SP-31 |
| R-U1 | test | `two_repositories_with_one_name_show_their_parent` | fails | SP-31 |
| R-U1 | test | `a_group_row_has_four_figures` | fails | SP-32 |
| R-U1 | test | `nothing_today_is_a_dash` | fails | SP-32 |
| R-U1 | test | `the_table_has_no_session_rows` | fails | SP-32 |
| R-U1 | test | `the_panel_lists_repositories_and_tickets` | fails | SP-32 |
| R-U1 | test | `an_unread_index_says_why` | fails | SP-32 |
| R-U2 | test | `only_a_grandchild_worked_on_lists_the_top_ticket_once` | fails | SP-31 |
| R-U2 | test | `a_deleted_ticket_shows_its_id` | fails | SP-31 |
| R-U2 | test | `six_days_ago_counts_and_eight_does_not` | fails | SP-31 |
| R-U2 | test | `the_panel_lists_repositories_and_tickets` | fails | SP-32 |
| R-S1 | test | `the_start_box_key_is_ctrl_shift_k` | fails | SP-21 |
| R-S1 | test | `the_shortcut_opens_the_box_for_claude_and_starts_nothing` | fails | SP-21 |
| R-S1 | test | `the_buttons_say_how_to_open_the_box` | fails | SP-21 |
| R-S2 | test | `one_account_is_narrow_and_lists_no_accounts` | fails | SP-22 |
| R-S2 | test | `five_accounts_and_twenty_folders_scroll_apart` | fails | SP-22 |
| R-S2 | test | `a_narrow_window_has_one_column` | fails | SP-22 |
| R-S2 | test | `tab_goes_round_search_folders_accounts_and_start` | fails | SP-22 |
| R-S2 | test | `arrows_move_the_focused_list_and_enter_starts` | fails | SP-22 |
| R-S2 | owner check | - | - | SP-22, SP-47 |
| R-S3 | test | `each_step_of_the_name_order_is_used_in_turn` | fails | SP-20 |
| R-S3 | test | `a_blank_or_email_nickname_counts_as_missing` | fails | SP-20 |
| R-S3 | test | `a_stale_claude_json_is_ignored` | fails | SP-20 |
| R-S3 | test | `two_equal_names_show_their_emails` | fails | SP-20 |
| R-S3 | test | `a_missing_broken_or_blank_profile_reads_as_nothing` | fails | SP-20 |
| R-S3 | test | `signing_in_leaves_the_name_empty` | fails | SP-20 |
| R-S3 | test | `the_first_account_takes_a_nickname` | fails | SP-20 |
| R-S3 | test | `kiln_usage_says_the_shown_name` | fails | SP-20 |
| R-S4 | test | `an_account_line_says_plan_and_what_is_left` | fails | SP-22 |
| R-S4 | test | `signed_out_signs_in_for_claude_and_a_shell_starts` | fails | SP-22 |
| R-S5 | test | `a_picked_account_survives_a_folder_change` | fails | SP-22 |
| R-C8 | test | `pictures_only_is_one_box` | fails | SP-42 |
| R-C8 | test | `an_empty_result_is_the_last_message_and_one_facts_line` | fails | SP-42 |
| R-C8 | test | `everything_is_seven_boxes` | fails | SP-42 |
| R-C8 | test | `a_missing_figure_is_left_out` | fails | SP-42 |
| R-C8 | test | `enter_on_a_result_card_says_got_it` | fails | SP-42 |
| R-C8 | test | `an_empty_result_shows_its_last_message_and_facts` | fails | SP-46 |
| R-C8 | owner check | - | - | SP-42, SP-46, SP-47 |
| R-C9 | test | `a_second_press_opens_the_picture` | fails | SP-43 |
| R-C9 | test | `escape_goes_back_one_step_at_a_time` | fails | SP-43 |
| R-C9 | test | `the_divider_stays_inside_the_picture` | fails | SP-43 |
| R-C9 | test | `the_wide_view_fits_the_window` | fails | SP-43 |
| R-C9 | test | `two_columns_need_three_boxes` | fails | SP-43 |
| R-C9 | test | `w_widens_and_escape_narrows` | fails | SP-43 |
| R-C9 | owner check | - | - | SP-43, SP-47 |
| R-C10 | test | `pictures_are_copied_and_numbered` | fails | SP-37 |
| R-C10 | test | `too_many_or_outside_pictures_are_refused` | fails | SP-37 |
| R-C10 | test | `a_failed_copy_leaves_nothing` | fails | SP-37 |
| R-C10 | test | `a_picture_that_is_gone_keeps_its_name` | fails | SP-43 |
| R-C11 | test | `agent_text_is_escaped` | fails | SP-44 |
| R-C11 | test | `a_picture_is_embedded` | fails | SP-44 |
| R-C11 | test | `a_missing_picture_is_named` | fails | SP-44 |
| R-C11 | test | `the_page_reads_in_light_and_dark` | fails | SP-44 |
| R-C11 | test | `the_file_name_is_safe` | fails | SP-44 |
| R-C11 | test | `a_finished_tree_gets_one_page` | fails | SP-44 |
| R-C11 | test | `the_setting_off_writes_no_page` | fails | SP-44 |
| R-C11 | test | `only_a_finished_tree_gets_a_page` | fails | SP-44 |
| R-C12 | test | `the_default_is_marked_and_not_chosen` | fails | SP-45 |
| R-C12 | test | `arrows_move_the_choice_and_stop_at_the_ends` | fails | SP-45 |
| R-C12 | test | `the_other_answers_are_as_before` | fails | SP-45 |
| R-C12 | test | `enter_alone_sends_nothing` | fails | SP-45 |
| R-C12 | test | `an_option_goes_with_its_note` | fails | SP-45 |
| R-C12 | test | `later_puts_the_card_aside` | fails | SP-45 |
| R-C12 | test | `down_starts_at_the_default` | fails | SP-45 |
| R-C12 | owner check | - | - | SP-45, SP-47 |
| R-G3 | test | `the_new_keys_have_their_defaults` | fails | SP-18 |
| R-G3 | test | `a_written_review_model_is_kept` | fails | SP-18 |
| R-G3 | test | `a_stored_model_of_the_users_stays_a_choice` | fails | SP-36 |
| R-G3 | test | `a_model_chosen_in_the_panel_is_saved_alone` | fails | SP-36 |
| R-G3 | test | `a_narrow_panel_holds_the_whole_header` | fails | SP-36 |
| R-G3 | test | `a_model_change_reaches_the_next_step` | fails | SP-36 |
| R-G4 | test | `the_ghosts_button_shows_while_ghosts_are_off` | fails | SP-23 |
| R-G4 | test | `the_panels_switch_is_the_settings_value` | fails | SP-36 |
| R-G4 | test | `stop_all_asks_once_and_stops_every_working_ghost` | fails | SP-36 |
| R-G5 | test | `the_mark_moves_only_while_ghosts_work` | fails | SP-23 |
| R-G5 | owner check | - | - | SP-23, SP-47 |
| R-B1 | test | `the_new_keys_make_a_round_trip` | fails | SP-18 |
| R-B1 | test | `an_unknown_name_is_ignored_and_a_new_button_takes_its_default_place` | fails | SP-23 |
| R-B1 | test | `a_moved_button_lands_at_its_new_place` | fails | SP-23 |
| R-B1 | test | `a_drag_starts_only_past_4_px` | fails | SP-23 |
| R-B1 | test | `a_saved_order_and_a_hidden_button_are_read_back` | fails | SP-23 |
| R-B2 | test | `settings_is_never_hidden_and_tickets_show_only_while_on` | fails | SP-23 |
| R-B2 | test | `a_change_keeps_what_another_process_wrote` | fails | SP-23 |
| R-B2 | test | `the_empty_bar_lists_every_item_with_its_mark` | fails | SP-26 |
| R-B2 | test | `choosing_a_hidden_item_brings_it_back` | fails | SP-26 |
| R-B2 | test | `hiding_twice_writes_the_name_once` | fails | SP-26 |
| R-B3 | test | `every_top_item_offers_hide_its_settings_and_the_list` | fails | SP-26 |
| R-B3 | test | `every_status_item_offers_hide_its_settings_and_the_list` | fails | SP-26 |
| R-B3 | test | `what_needs_the_user_and_the_card_button_cannot_be_hidden` | fails | SP-26 |
| R-B3 | test | `the_menu_key_opens_the_list_of_a_focused_button` | fails | SP-26 |
| R-B3 | owner check | - | - | SP-26, SP-47 |
| R-T1 | test | `output_is_counted` | fails | SP-30 |
| R-T1 | test | `scrolling_up_shows_the_jump_button_and_the_bottom_hides_it` | fails | SP-30 |
| R-T1 | test | `new_output_marks_the_button_and_the_text_stays` | fails | SP-30 |
| R-T1 | test | `a_click_jumps_down_and_the_terminal_keeps_the_keyboard` | fails | SP-30 |
| R-T1 | test | `the_button_sits_above_the_pinned_prompt` | fails | SP-30 |
| R-T1 | test | `a_full_screen_program_has_no_jump_button` | fails | SP-30 |
| R-P1 | test | `half_the_window_or_what_the_terminals_leave` | fails | SP-27 |
| R-P1 | test | `the_oldest_keeps_its_width_when_it_cannot_share` | fails | SP-27 |
| R-P1 | test | `panels_never_take_more_than_half` | fails | SP-28 |
| R-P1 | test | `one_panel_stops_at_half` | fails | SP-28 |
| R-P1 | test | `todo_and_ghosts_resize_like_the_rest` | fails | SP-28 |
| R-P1 | test | `the_oldest_panel_makes_room_and_comes_back` | fails | SP-28 |
| R-P2 | test | `opening_shares_and_closing_gives_back` | fails | SP-27 |
| R-P2 | test | `two_narrow_panels_share_the_floor` | fails | SP-27 |
| R-P2 | test | `a_drag_keeps_the_pair_or_stops_at_the_limit` | fails | SP-27 |
| R-P2 | test | `diff_and_tickets_share_the_half` | fails | SP-28 |
| R-P2 | test | `a_handle_between_two_keeps_their_sum` | fails | SP-28 |
| R-P2 | test | `a_double_click_shares_evenly` | fails | SP-28 |
| R-P3 | test | `a_long_line_can_be_read_to_its_end` | fails | SP-29 |
| R-P3 | test | `wrap_cuts_a_line_into_whole_rows` | fails | SP-29 |
| R-P3 | test | `the_sideways_limit_is_the_longest_line` | fails | SP-29 |
| R-P3 | test | `each_file_keeps_its_own_offset` | fails | SP-29 |
| R-P3 | test | `wrap_shows_the_whole_line_and_is_remembered` | fails | SP-29 |
| R-P4 | test | `a_smaller_window_draws_in_proportion` | fails | SP-27 |
| R-P4 | test | `older_ui_files_load_and_keep_a_wide_panel` | fails | SP-27 |
| R-P4 | test | `widths_and_wrap_survive_a_restart` | fails | SP-27 |
| R-P4 | test | `a_smaller_window_draws_smaller_and_keeps_the_widths` | fails | SP-28 |
| R-B4 | test | `an_empty_card_button_is_the_icon_alone` | fails | SP-24 |
| R-B4 | test | `the_card_button_names_the_most_urgent_and_lists_the_rest` | fails | SP-24 |
| R-B4 | test | `info_alone_opens_on_info` | fails | SP-24 |
| R-B4 | test | `the_card_button_opens_and_closes_from_one_place` | fails | SP-24 |
| R-B5 | test | `status_bar_text_is_clamped` | fails | SP-18 |
| R-B5 | test | `a_status_bar_text_that_is_not_a_whole_number_reads_as_12` | fails | SP-18 |
| R-B5 | test | `the_strip_and_meters_grow_with_the_text` | fails | SP-25 |
| R-B5 | test | `a_drag_snaps_to_whole_text_sizes_and_stops_at_the_limits` | fails | SP-25 |
| R-B5 | test | `a_bigger_bar_drops_items_in_the_same_order` | fails | SP-25 |
| R-B5 | test | `dragging_the_top_edge_saves_the_size_once` | fails | SP-25 |
| R-B5 | test | `a_double_click_on_the_edge_resets_the_size` | fails | SP-25 |
| R-B5 | test | `the_status_bar_text_size_steps_and_saves` | fails | SP-25 |
| R-B5 | owner check | - | - | SP-18, SP-25, SP-47 |
| R-B6 | test | `the_limit_bars_are_72_px_at_the_default_size` | fails | SP-25 |
| R-B7 | test | `a_mark_has_its_own_place_for_1_10_and_99` | fails | SP-21 |
| R-B7 | test | `a_tab_without_a_number_keeps_the_places` | fails | SP-21 |
| R-B7 | owner check | - | - | SP-21, SP-47 |
| R-A1 | test | `both_briefs_ask_for_the_issues_block` | fails | SP-01 |
| R-A1 | test | `the_glossary_names_cards_and_phases` | fails | SP-01 |
| R-A1 | test | `the_map_names_what_exists` | fails | SP-01 |
| R-A1 | review | - | - | SP-01 |
| R-A2 | test | `the_speed_page_holds_nothing_personal` | fails | SP-01 |
| R-A2 | test | `the_speed_page_data_parses` | fails | SP-01 |
| R-A2 | test | `every_repeated_issue_has_an_outcome` | fails | SP-47 |
| R-A2 | test | `the_page_lists_each_repeat` | fails | SP-47 |
| R-A2 | review | - | - | SP-01, SP-47 |
| R-A3 | test | `claude_md_does_not_grow` | fails | SP-01 |
| R-A3 | test | `claude_md_has_the_planning_section` | fails | SP-01 |
| R-A3 | review | - | - | SP-01 |
| R-V1 | test | `tokens_are_characters_by_four` | fails | SP-17 |
| R-V1 | test | `a_failed_command_is_not_trimmed_by_kiln` | fails | SP-17 |
| R-V1 | test | `transcript_totals` | fails | SP-17 |
| R-V1 | test | `no_text_leaves_the_transcripts` | fails | SP-17 |
| R-V1 | review | - | - | SP-17 |
| R-M1 | test | `a_child_the_queue_never_starts_does_not_hold_the_pull_request` (row 29) | fails | SP-02 |
| R-M1 | test | `a_stopped_sibling_raises_one_card_that_says_so` (row 32) | fails | SP-02 |
| R-M1 | test | `opening_without_a_stopped_sibling_opens_the_pull_request` (row 32) | fails | SP-02 |
| R-M1 | test | `going_on_with_a_stopped_sibling_lets_both_into_one_pull_request` (row 32) | fails | SP-02 |
| R-M1 | test | `a_shared_branch_after_a_squash_merge_leaves_the_merged_commits_behind` (row 31) | fails | SP-02 |
| R-M1 | test | `a_follower_shows_the_pull_request_of_the_run_it_joined` (row 34) | fails | SP-02 |
| R-M1 | test | `two_workspaces_with_the_same_ticket_id_keep_both_runs` (row 65) | fails | SP-03 |
| R-M1 | test | `a_stop_in_one_workspace_leaves_the_other_running` (row 65) | fails | SP-03 |
| R-M1 | test | `a_state_file_of_version_1_loads` (row 65) | fails | SP-03 |
| R-M1 | test | `a_stop_file_of_bare_ids_stops_them_in_every_workspace` (row 65) | fails | SP-03 |
| R-M1 | test | `taking_one_ticket_out_of_a_stop_of_all_keeps_other_workspaces_stopped` (row 65) | fails | SP-03 |
| R-M1 | test | `a_blocked_ticket_is_held_and_covered_by_a_stop_of_all` (row 66) | fails | SP-04 |
| R-M1 | test | `a_run_left_working_is_marked_lost_with_ghosts_off` (row 70) | fails | SP-04 |
| R-M1 | test | `an_error_stays_until_it_is_closed` (row 71) | fails | SP-04 |
| R-M1 | test | `the_log_is_read_again_only_when_it_changed` (row 69) | fails | SP-04 |
| R-M1 | test | `quitting_returns_at_once_while_a_step_ends` (row 68) | fails | SP-04 |
| R-M1 | test | `starting_a_ticket_that_is_not_allowed_changes_no_stop` (row 74) | fails | SP-04 |
| R-M1 | test | `a_start_request_is_taken_once` (row 67) | fails | SP-05 |
| R-M1 | test | `start_beside_a_director_hands_the_wish_over` (row 67) | fails | SP-05 |
| R-M1 | test | `start_beside_a_director_of_another_workspace_says_so` (row 67) | fails | SP-05 |
| R-M1 | test | `a_new_director_drops_old_start_requests` (row 67) | fails | SP-05 |
| R-M1 | test | `a_ghost_session_raises_no_script_card` (row 35) | fails | SP-05 |
| R-M1 | test | `a_step_books_the_tokens_of_its_transcript` (row 36) | fails | SP-05 |
| R-M1 | test | `an_unknown_absolute_path_keeps_only_its_name` (row 54) | fails | SP-06 |
| R-M1 | test | `what_is_not_a_folder_stays` (row 54) | fails | SP-06 |
| R-M1 | test | `a_command_asked_about_keeps_its_paths` (row 54) | fails | SP-06 |
| R-M1 | test | `options_waiting_and_titles_are_scrubbed` (row 55) | fails | SP-06 |
| R-M1 | test | `a_network_picture_is_not_read` (row 58) | fails | SP-06 |
| R-M1 | test | `only_the_open_workspaces_ghosts_are_the_phones` (row 61) | fails | SP-06 |
| R-M1 | test | `a_202_is_logged_as_pending` (rows 57, 73) | fails | SP-07 |
| R-M1 | test | `one_phone_takes_at_most_two_streams` (row 59) | fails | SP-07 |
| R-M1 | test | `the_same_option_on_both_sides_names_who_was_first` (row 62) | fails | SP-07 |
| R-M1 | test | `a_phone_allows_a_ghosts_ticket_on_the_second_press` (row 63) | fails | SP-07 |
| R-M1 | test | `a_ghost_not_allowed_offers_allow_not_start` (row 63) | fails | SP-07 |
| R-M1 | test | `a_phone_is_reachable_only_while_tailscale_leads_here` (row 10) | fails | SP-08 |
| R-M1 | test | `a_slow_address_holds_up_no_other_phone` (row 12) | fails | SP-08 |
| R-M1 | test | `a_failed_send_is_told` (row 13) | fails | SP-08 |
| R-M1 | test | `the_key_is_read_by_the_sender_and_a_damaged_one_is_said` (row 15) | fails | SP-08 |
| R-M1 | test | `the_link_is_looked_at_often_while_a_phone_can_use_it` (row 60) | fails | SP-08 |
| R-M1 | test | `an_urgent_card_never_moves_what_is_typed_in` (row 81) | fails | SP-09 |
| R-M1 | test | `an_answered_card_falls_below_the_urgent_ones` (row 82) | fails | SP-09 |
| R-M1 | test | `busy_streams_never_grey_the_page` (row 83) | fails | SP-09 |
| R-M1 | test | `a_picture_opens_large_and_closes_by_keyboard` (row 85) | fails | SP-09 |
| R-M1 | test | `a_split_of_an_account_shell_stays_under_the_account` (row 24) | fails | SP-10 |
| R-M1 | test | `a_new_tab_beside_an_account_shell_stays_under_the_account` (row 24) | fails | SP-10 |
| R-M1 | test | `a_split_of_your_own_shell_sets_no_account_folder` (row 24) | fails | SP-10 |
| R-M1 | test | `a_restored_account_shell_comes_back_under_the_account` (row 24) | fails | SP-10 |
| R-M1 | test | `a_shell_of_a_removed_account_stays_on_offer` (row 24) | fails | SP-10 |
| R-M1 | test | `a_saved_tab_keeps_its_account` (row 24) | fails | SP-10 |
| R-M1 | test | `a_session_is_continued_only_once_its_message_is_pasted` (row 47) | fails | SP-10 |
| R-M1 | test | `a_typed_into_session_is_not_marked_continued` (row 47) | fails | SP-10 |
| R-M1 | test | `a_box_hidden_by_zoom_opens_on_the_next_press` (row 1) | fails | SP-11 |
| R-M1 | test | `grown_details_scale_with_the_zoom` (row 2) | fails | SP-11 |
| R-M1 | test | `arrows_move_from_a_button_inside_a_box` (row 3) | fails | SP-11 |
| R-M1 | test | `tab_brings_an_offscreen_box_into_view` (row 4) | fails | SP-11 |
| R-M1 | test | `a_blocker_line_runs_between_the_boxes` (row 5) | fails | SP-11 |
| R-M1 | test | `a_graph_tab_comes_back_with_its_pull_request_box` (row 6) | fails | SP-11 |
| R-M1 | test | `dragging_and_scrolling_move_the_graph` (row 6) | fails | SP-11 |
| R-M1 | test | `two_hundred_tickets_are_placed_in_a_bounded_number_of_passes` (row 7) | fails | SP-11 |
| R-M1 | test | `a_branch_does_not_fold_by_itself_while_shown` (row 75) | fails | SP-12 |
| R-M1 | test | `an_unchanged_tree_is_not_rebuilt` (row 77) | fails | SP-12 |
| R-M1 | test | `the_ticket_button_needs_tickets` (row 78) | fails | SP-12 |
| R-M1 | test | `the_newest_card_speaks_for_a_pull_request` (row 79) | fails | SP-12 |
| R-M1 | test | `a_chevron_names_its_ticket` (row 80) | fails | SP-12 |
| R-M1 | test | `a_model_limit_without_the_suffix_covers_the_long_context_model` (row 52, `fresh.rs`) | fails | SP-13 |
| R-M1 | test | `a_long_context_key_offers_to_continue` (row 52, `e2e/fresh.rs`) | fails | SP-13 |
| R-M1 | test | `the_message_at_its_fullest_keeps_the_cards` (row 48, `fresh.rs`) | fails | SP-13 |
| R-M1 | test | `a_quoted_ticket_id_does_not_bind_a_continuation` (row 50, `session/tests.rs`) | fails | SP-13 |
| R-M1 | test | `words_typed_before_a_continuation_still_bind` (row 50, `session/tests.rs`) | fails | SP-13 |
| R-M1 | test | `the_kit_is_known_by_its_files` (row 41) | fails | SP-14 |
| R-M1 | test | `a_bare_kit_version_is_replaced_without_a_mark` (row 41) | fails | SP-14 |
| R-M1 | test | `the_first_change_on_the_settings_page_is_marked` (row 42) | fails | SP-14 |
| R-M1 | test | `work_on_another_computer_counts_for_its_ticket` (row 43) | fails | SP-14 |
| R-M1 | test | `usage_after_the_retro_adds_to_the_recorded_cost` (row 44) | fails | SP-14 |
| R-M1 | test | `rows_of_one_model_are_added_before_the_extra_is_priced` (row 44) | fails | SP-14 |
| R-M1 | test | `a_removed_worktree_counts_for_its_repository` (row 45) | fails | SP-14 |
| R-M1 | test | `a_removed_worktree_is_remembered` (row 45) | fails | SP-14 |
| R-M1 | test | `spike_target_is_capped` (row 19) | fails | SP-15 |
| R-M1 | test | `a_line_typed_into_a_new_shell_is_run` (row 17) | fails | SP-16: not written; the flake was not found in the last 60 failed CI runs nor reproduced, as plan step 3 allows |
| R-M1 | test | `the_old_scratch_result_cards_key_leaves_result_cards_on` (row 035) | fails | SP-18 |
| R-M1 | test | `an_account_without_figures_says_so` (row 39) | fails | SP-24 |
| R-M1 | test | `the_fresh_button_shrinks_before_anything_hides` (row 51) | fails | SP-24 |
| R-M1 | test | `a_removed_account_counts_nowhere` (row 38) | fails | SP-31 |
| R-M1 | test | `a_learned_account_survives_prune` (row 40) | fails | SP-31 |
| R-M1 | test | `a_result_is_told_without_folders_failed_parts_first` (row 56) | fails | SP-46 |
| R-M1 | test | `only_pictures_named_by_the_card_are_found` (row 56) | fails | SP-46 |
| R-M1 | test | `the_mock_and_diff_are_named_not_sent` (row 56) | fails | SP-46 |
| R-M1 | test | `a_result_card_reads_as_text_and_opens_one_part_at_a_time` (row 56) | fails | SP-46 |
| R-M2 | test | `the_owner_list_is_complete` | fails | SP-47 |
| R-M2 | review | - | - | SP-02, SP-04, SP-05, SP-06, SP-07, SP-08, SP-09, SP-11, SP-12, SP-13, SP-14, SP-47 |
| R-V2 | test | `macos_shards_by_slice` | fails | SP-15 |
| R-V2 | test | `windows_builds_smoke_from_the_test_job` | fails | SP-15 |
| R-V2 | test | `workflows_parse` | fails | SP-15 |
| R-V2 | test | `no_system_loses_a_test` | fails | SP-15 |
| R-V2 | test | `the_page_states_both_medians` | fails | SP-47 |
| R-V2 | review | - | - | SP-15, SP-47 |
| R-V3 | test | `the_page_states_both_medians` | fails | SP-47 |
| R-V3 | review | - | - | SP-47 |
| R-V4 | test | `a_silent_run_gives_the_shell_back` | fails | SP-16 |
| R-V4 | test | `the_run_timers_are_ten_and_five_seconds` | fails | SP-16 |
| R-V4 | test | `session_events_are_read_every_two_seconds` | fails | SP-16 |
| R-V4 | test | `a_shell_left_by_its_agent_ends_the_session_and_is_not_the_agent` | fails | SP-16 |
| R-V4 | test | `a_missed_target_is_explained` | fails | SP-47 |
| R-V4 | review | - | - | SP-15, SP-16, SP-47 |
| R-G6 | test | `a_yes_on_a_parent_covers_child_and_grandchild_also_added_later` | fails | SP-34 |
| R-G6 | test | `a_new_yes_covers_tickets_that_were_already_below` | fails | SP-34 |
| R-G6 | test | `a_ticket_below_with_another_repository_is_not_covered` | fails | SP-34 |
| R-G6 | test | `an_old_yes_counts_for_the_tree` | fails | SP-34 |
| R-G6 | test | `the_queue_takes_an_unlabelled_descendant_and_not_its_parent` | fails | SP-34 |
| R-G6 | test | `taking_the_label_off_the_parent_starts_nothing_new` | fails | SP-34 |
| R-G6 | test | `an_agent_moving_a_ticket_in_raises_one_card` | fails | SP-34 |
| R-G6 | test | `the_user_moving_a_ticket_in_covers_it_at_once` | fails | SP-34 |
| R-G7 | test | `each_agent_says_whose_is_used` | fails | SP-35 |
| R-G7 | test | `the_projects_agent_wins_over_yours` | fails | SP-35 |
| R-G7 | test | `a_workspace_copy_is_kilns_with_its_path` | fails | SP-35 |
| R-G7 | test | `an_own_builder_is_used_by_a_session_and_a_ghost` | fails | SP-35 |
| R-G7 | test | `settings_says_whose_agent_is_used` | fails | SP-35 |
