pub mod asker;
pub mod clipboard;
pub mod clipboard_demo;
pub mod composer;
pub mod demo;
pub mod launcher;
pub mod launcher_demo;
pub mod resident;
pub mod resident_demo;
pub mod root;
pub mod saved_list_demo;
pub mod screens;
pub mod settings;
pub mod settings_demo;
pub mod text_area;

#[cfg(test)]
mod clipboard_delete_tests;
#[cfg(test)]
mod clipboard_image_tests;
#[cfg(test)]
mod clipboard_kind_tests;
#[cfg(test)]
mod clipboard_preview_tests;
#[cfg(test)]
mod clipboard_tests;
#[cfg(test)]
mod clipboard_tidy_tests;
#[cfg(test)]
mod clipboard_wrap_tests;
#[cfg(test)]
mod launcher_files_tests;
#[cfg(test)]
mod launcher_icons_tests;
#[cfg(test)]
mod launcher_system_tests;
#[cfg(test)]
mod launcher_tests;
#[cfg(test)]
mod launcher_web_tests;
#[cfg(test)]
mod new_request_tests;
#[cfg(test)]
mod resident_tests;
#[cfg(test)]
mod saved_list_launch_tests;
#[cfg(test)]
mod saved_list_tests;
#[cfg(test)]
mod saved_list_trash_tests;
#[cfg(test)]
mod screens_tests;
#[cfg(test)]
mod settings_tests;
#[cfg(test)]
mod tests;
