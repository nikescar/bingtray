//! Bingtray eframe UI (Cross-platform: Desktop, Android, WASM)
//!
//! This module provides the main eframe application UI that works across all platforms.
//! Platform-specific functionality is injected via traits.

use crate::{BingImage, Config, Settings};
pub use crate::dlg_settings_stt::DlgSettings;
use crate::utils::sanitize_filename;
#[cfg(not(target_os = "android"))]
use crate::install;
use image;
#[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
#[cfg(target_os = "linux")]
use crate::api_setwallpaper::check_user_mismatch;
use eframe::egui;
use egui_i18n::tr;
use egui::{Image, Pos2, pos2, Rect, Sense, Shape, Stroke, Vec2, emath};
use egui::epaint::StrokeKind;
use egui_material3::{menu, menu_item, top_app_bar};
use egui_material3::material_symbol::{
    ICON_SETTINGS,
    ICON_MENU,
    ICON_INFO,
    ICON_STAR,
    ICON_STAR_OUTLINE,
    ICON_BLOCK,
};
use eframe::egui::{Color32};
// Theme loading is done in main.rs, not here
use std::path::PathBuf;
use egui_material3::*;
use poll_promise::Promise;
use log::{trace, warn, info, error};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use std::collections::{HashMap, HashSet};

// Static variables for menu and search toggles
static MENU_TOGGLE: AtomicBool = AtomicBool::new(false);
static SEARCH_TOGGLE: AtomicBool = AtomicBool::new(false);
static SETTINGS_TOGGLE: AtomicBool = AtomicBool::new(false);
static ABOUT_TOGGLE: AtomicBool = AtomicBool::new(false);

// Static flags for menu actions
static MENU_SHOW_APP: AtomicBool = AtomicBool::new(false);
static MENU_CACHE_DIR: AtomicBool = AtomicBool::new(false);
static MENU_NEXT_MARKET: AtomicBool = AtomicBool::new(false);
static MENU_KEEP_CURRENT: AtomicBool = AtomicBool::new(false);
static MENU_BLACKLIST_CURRENT: AtomicBool = AtomicBool::new(false);
static MENU_RANDOM_FAVORITE: AtomicBool = AtomicBool::new(false);
static MENU_INSTALL: AtomicBool = AtomicBool::new(false);
static MENU_QUIT: AtomicBool = AtomicBool::new(false);

/// Carousel filter type
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum CarouselFilter {
    All,
    Favorite,
    Blacklisted,
    Unprocessed,
}

impl CarouselFilter {
    fn to_image_status(&self) -> Option<crate::db::ImageStatus> {
        match self {
            CarouselFilter::All => None,
            CarouselFilter::Favorite => Some(crate::db::ImageStatus::KeepFavorite),
            CarouselFilter::Blacklisted => Some(crate::db::ImageStatus::Blacklisted),
            CarouselFilter::Unprocessed => Some(crate::db::ImageStatus::Unprocessed),
        }
    }

    fn label(&self) -> &'static str {
        match self {
            CarouselFilter::All => "All",
            CarouselFilter::Favorite => "Favorites",
            CarouselFilter::Blacklisted => "Blacklisted",
            CarouselFilter::Unprocessed => "Unprocessed",
        }
    }
}

/// Trait for platform-specific wallpaper setting
pub trait WallpaperSetter: Send + Sync {
    fn set_wallpaper_from_bytes(&self, bytes: &[u8]) -> std::io::Result<bool>;
}

/// Trait for platform-specific screen size detection
pub trait ScreenSizeProvider: Send + Sync {
    fn get_screen_size(&self) -> std::io::Result<(i32, i32)>;
}

/// Image in the carousel
#[derive(Clone)]
#[cfg_attr(feature = "serde", derive(serde::Deserialize, serde::Serialize))]
pub struct CarouselImage {
    pub title: String,
    pub copyright: String,
    pub copyright_link: String,
    pub base_url: String,        // Original database URL (without size params)
    pub thumbnail_url: String,
    pub full_url: String,
    #[cfg_attr(feature = "serde", serde(skip))]
    pub image_bytes: Option<Vec<u8>>,
    pub status: Option<String>, // Image status: "unprocessed", "keepfavorite", "blacklisted"
}

/// Resource for handling HTTP responses
struct Resource {
    response: ehttp::Response,
    text: Option<String>,
    image: Option<Image<'static>>,
}

impl Resource {
    fn from_response(ctx: &egui::Context, response: ehttp::Response) -> Self {
        let content_type = response.content_type().unwrap_or_default();
        if content_type.starts_with("image/") {
            ctx.include_bytes(response.url.clone(), response.bytes.clone());
            ctx.request_repaint();
            let image = Image::from_uri(response.url.clone());
            trace!("Image URL: {} (size: {} bytes)", response.url, response.bytes.len());

            Self {
                response,
                text: None,
                image: Some(image),
            }
        } else {
            let text = response.text();
            let text = text.map(|text| text.to_owned());

            Self {
                response,
                text,
                image: None,
            }
        }
    }
}

/// Main Bingtray application state
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct BingtrayApp {
    title: String,
    title_bar: bool,
    collapsible: bool,
    resizable: bool,
    constrain: bool,
    anchored: bool,
    #[cfg_attr(feature = "serde", serde(skip))]
    anchor: egui::Align2,
    #[cfg_attr(feature = "serde", serde(skip))]
    anchor_offset: egui::Vec2,

    url: String,
    #[cfg_attr(feature = "serde", serde(skip))]
    promise: Option<Promise<ehttp::Result<Resource>>>,
    #[cfg_attr(feature = "serde", serde(skip))]
    wallpaper_status: Option<String>,
    #[cfg_attr(feature = "serde", serde(skip))]
    wallpaper_start_time: Option<SystemTime>,
    #[cfg_attr(feature = "serde", serde(skip))]
    carousel_images: Vec<CarouselImage>,
    #[cfg_attr(feature = "serde", serde(skip))]
    carousel_promises: Vec<Promise<ehttp::Result<CarouselImage>>>,
    selected_carousel_image: Option<CarouselImage>,
    main_panel_image: Option<CarouselImage>,
    #[cfg_attr(feature = "serde", serde(skip))]
    main_panel_promise: Option<Promise<ehttp::Result<CarouselImage>>>,
    #[cfg_attr(feature = "serde", serde(skip))]
    image_cache: HashMap<String, CarouselImage>,
    #[cfg_attr(feature = "serde", serde(skip))]
    bing_api_promise: Option<Promise<Result<Vec<BingImage>, String>>>,
    #[cfg_attr(feature = "serde", serde(skip))]
    config: Option<Config>,
    #[cfg_attr(feature = "serde", serde(skip))]
    market_code_index: usize,
    #[cfg_attr(feature = "serde", serde(skip))]
    infinite_scroll_page_index: usize,
    #[cfg_attr(feature = "serde", serde(skip))]
    current_market_codes: Vec<String>,
    #[cfg_attr(feature = "serde", serde(skip))]
    scroll_position: f32,
    carousel_scroll_offset: f32,
    #[cfg_attr(feature = "serde", serde(skip))]
    loading_more: bool,
    #[cfg_attr(feature = "serde", serde(skip))]
    square_corners: [Pos2; 4],
    #[cfg_attr(feature = "serde", serde(skip))]
    square_size_factor: f32,
    #[cfg_attr(feature = "serde", serde(skip))]
    wallpaper_setter: Option<Arc<dyn WallpaperSetter + Send + Sync>>,
    #[cfg_attr(feature = "serde", serde(skip))]
    screen_size_provider: Option<Arc<dyn ScreenSizeProvider + Send + Sync>>,
    #[cfg_attr(feature = "serde", serde(skip))]
    square_center: Pos2,
    #[cfg_attr(feature = "serde", serde(skip))]
    dragging_corner: Option<usize>,
    #[cfg_attr(feature = "serde", serde(skip))]
    screen_ratio: f32,
    #[cfg_attr(feature = "serde", serde(skip))]
    reset_rectangle_for_new_image: bool,
    #[cfg_attr(feature = "serde", serde(skip))]
    current_main_image_url: Option<String>,
    #[cfg_attr(feature = "serde", serde(skip))]
    cached_screen_size: Option<(f32, f32)>,
    #[cfg_attr(feature = "serde", serde(skip))]
    screen_size_failed: bool,
    #[cfg_attr(feature = "serde", serde(skip))]
    seen_image_names: HashSet<String>,
    #[cfg_attr(feature = "serde", serde(skip))]
    image_display_rect: Option<egui::Rect>,
    #[cfg_attr(feature = "serde", serde(skip))]
    showing_historical: bool,
    #[cfg_attr(feature = "serde", serde(skip))]
    market_exhausted: bool,
    #[cfg_attr(feature = "serde", serde(skip))]
    market_code_timestamps: HashMap<String, i64>,
    #[cfg_attr(feature = "serde", serde(skip))]
    all_data_exhausted: bool,
    #[cfg_attr(feature = "serde", serde(skip))]
    showing_cached: bool,
    #[cfg_attr(feature = "serde", serde(skip))]
    cached_page_index: usize,
    // Legacy tray logic - DEPRECATED, use ViewModel instead
    // #[cfg_attr(feature = "serde", serde(skip))]
    // tray_logic: Option<CalcBingimage>,
    // ViewModel for new architecture
    #[cfg_attr(feature = "serde", serde(skip))]
    viewmodel: Option<crate::viewmodel::ViewModel>,
    // User mismatch warning
    #[cfg_attr(feature = "serde", serde(skip))]
    user_mismatch_warning: Option<String>,
    // Menu state
    #[cfg_attr(feature = "serde", serde(skip))]
    menu_open: bool,
    #[cfg_attr(feature = "serde", serde(skip))]
    menu_anchor_rect: Option<Rect>,
    #[cfg_attr(feature = "serde", serde(skip))]
    menu_selected: String,
    // Loading dialog state
    #[cfg_attr(feature = "serde", serde(skip))]
    bing_loading_dialog_open: bool,
    #[cfg_attr(feature = "serde", serde(skip))]
    bing_loading_status: String,
    #[cfg_attr(feature = "serde", serde(skip))]
    bing_loading_progress: Option<Arc<std::sync::Mutex<String>>>,
    // Settings
    settings: Settings,
    // Dialog states
    #[cfg_attr(feature = "serde", serde(skip))]
    dlg_settings: DlgSettings,
    #[cfg_attr(feature = "serde", serde(skip))]
    dlg_about: crate::dlg_about_stt::DlgAbout,
    // Installation status (desktop only)
    #[cfg(not(target_os = "android"))]
    #[cfg_attr(feature = "serde", serde(skip))]
    install_status: crate::install_stt::InstallStatus,
    #[cfg(not(target_os = "android"))]
    #[cfg_attr(feature = "serde", serde(skip))]
    install_dialog_open: bool,
    #[cfg(not(target_os = "android"))]
    #[cfg_attr(feature = "serde", serde(skip))]
    install_message: String,
    #[cfg(not(target_os = "android"))]
    #[cfg_attr(feature = "serde", serde(skip))]
    install_in_progress: bool,
    // Update status (both desktop and Android)
    #[cfg_attr(feature = "serde", serde(skip))]
    update_status: String,
    #[cfg_attr(feature = "serde", serde(skip))]
    update_available: bool,
    #[cfg_attr(feature = "serde", serde(skip))]
    update_checking: bool,
    #[cfg_attr(feature = "serde", serde(skip))]
    update_download_url: String,
    #[cfg_attr(feature = "serde", serde(skip))]
    update_current_version: String,
    #[cfg_attr(feature = "serde", serde(skip))]
    update_latest_version: String,
    // HTTP cache
    #[cfg_attr(feature = "serde", serde(skip))]
    ehttp_cache: Option<Arc<crate::ehttp_cache::EhttpCache>>,
    // Database
    #[cfg_attr(feature = "serde", serde(skip))]
    // db: Option<Arc<BingImageDb>>, // Removed - replaced by ViewModel
    // Carousel filter state
    _old_carousel_filter: Option<usize>,  // Deprecated - replaced by new ViewModel carousel
    // Track if we've loaded cached main panel image
    #[cfg_attr(feature = "serde", serde(skip))]
    cached_image_loaded: bool,
    // Page navigation input
    #[cfg_attr(feature = "serde", serde(skip))]
    page_input: String,

    // NEW: Carousel state (ViewModel-driven)
    #[cfg_attr(feature = "serde", serde(skip))]
    carousel_filter: CarouselFilter,
    #[cfg_attr(feature = "serde", serde(skip))]
    carousel_scroll_positions: HashMap<CarouselFilter, f32>,
    #[cfg_attr(feature = "serde", serde(skip))]
    carousel_pages: HashMap<(CarouselFilter, usize), Vec<CarouselImage>>,
    #[cfg_attr(feature = "serde", serde(skip))]
    carousel_current_page: usize,
    #[cfg_attr(feature = "serde", serde(skip))]
    carousel_total_count: Option<usize>,
    #[cfg_attr(feature = "serde", serde(skip))]
    carousel_loading: bool,

    // Progressive carousel loading state
    #[cfg_attr(feature = "serde", serde(skip))]
    carousel_all_images: HashMap<CarouselFilter, Vec<CarouselImage>>,
    #[cfg_attr(feature = "serde", serde(skip))]
    carousel_loaded_images: Vec<CarouselImage>,
    #[cfg_attr(feature = "serde", serde(skip))]
    carousel_next_batch_index: usize,
    #[cfg_attr(feature = "serde", serde(skip))]
    carousel_last_scroll_center: usize,

    // NEW: Main panel state
    #[cfg_attr(feature = "serde", serde(skip))]
    selected_image_url: Option<String>,
    #[cfg_attr(feature = "serde", serde(skip))]
    main_image_bytes: Option<Vec<u8>>,
    #[cfg_attr(feature = "serde", serde(skip))]
    main_image_url: Option<String>,  // URL that main_image_bytes belongs to
    #[cfg_attr(feature = "serde", serde(skip))]
    main_image_loading: bool,
    #[cfg_attr(feature = "serde", serde(skip))]
    crop_coords: Option<crate::viewmodel::CropCoords>,
    #[cfg_attr(feature = "serde", serde(skip))]
    show_crop_selector: bool,
}

impl Default for BingtrayApp {
    fn default() -> Self {
        let config = Config::new().ok();
        info!("Config creation result: {:?}", config.is_some());
        
        // Market code loading functions removed, using default
        let (current_market_codes, market_code_timestamps) = {
            info!("Using default market codes (market code loading functions removed)");
            (vec!["en-US".to_string()], std::collections::HashMap::new())
        };
        info!("Final market codes: {:?}", current_market_codes);

        // Check for user mismatch (desktop user vs runtime user) - Linux only
        #[cfg(target_os = "linux")]
        let user_mismatch_warning = {
            let (current_user, desktop_user, is_different) = check_user_mismatch();
            if is_different {
                let warning = format!(
                    "Warning: Running as '{}' but desktop session is owned by '{}'. Wallpaper setting may not work.",
                    current_user, desktop_user
                );
                info!("{}", warning);
                Some(warning)
            } else {
                info!("User check: running as '{}', desktop user '{}' - OK", current_user, desktop_user);
                None
            }
        };

        #[cfg(not(target_os = "linux"))]
        let user_mismatch_warning = None;

        // Get actual screen size for rectangle calculation
        let (screen_width, screen_height) = Self::get_initial_screen_size();
        let screen_ratio = screen_width / screen_height;
        
        info!("Detected screen size: {}x{}, ratio: {:.2}", screen_width, screen_height, screen_ratio);
        
        // Initialize rectangle based on screen dimensions (scaled down to fit in UI)
        let rect_scale_factor = 0.3; // Start with 30% of screen size
        let rect_width = screen_width * rect_scale_factor;
        let rect_height = screen_height * rect_scale_factor;

        // Center the rectangle initially
        let square_center = pos2(400.0, 300.0); // Will be updated when image is loaded
        let half_width = rect_width / 2.0;
        let half_height = rect_height / 2.0;

        let square_corners = [
            pos2(square_center.x - half_width, square_center.y - half_height), // Top-left
            pos2(square_center.x + half_width, square_center.y - half_height), // Top-right
            pos2(square_center.x + half_width, square_center.y + half_height), // Bottom-right
            pos2(square_center.x - half_width, square_center.y + half_height), // Bottom-left
        ];

        // Initialize ehttp cache before moving config
        let ehttp_cache = {
            let cache_dir = config.as_ref().map(|c| c.cached_dir.join("ehttp"));
            Some(Arc::new(crate::ehttp_cache::EhttpCache::new(
                cache_dir,
                7 * 24 * 3600, // 7 days TTL for image responses
            )))
        };

        // Database initialization removed - now handled by ViewModel

        // Initialize ViewModel with async mode for GUI
        let viewmodel = config.as_ref().and_then(|c| {
            crate::viewmodel::ViewModel::new_async(c.config_dir.join("bingtray.db")).ok()
        });

        Self {
            title: "BingtrayApp Window".to_owned(),
            title_bar: false,
            collapsible: false,
            resizable: false,
            constrain: false,
            anchored: true,
            anchor: egui::Align2::CENTER_TOP,
            anchor_offset: egui::Vec2::ZERO,

            url: String::new(),
            promise: Default::default(),
            wallpaper_status: None,
            wallpaper_start_time: None,
            carousel_images: Vec::new(),
            carousel_promises: Vec::new(),
            selected_carousel_image: None,
            main_panel_image: None,
            main_panel_promise: None,
            image_cache: std::collections::HashMap::new(),
            bing_api_promise: None,
            config,
            market_code_index: 0,
            infinite_scroll_page_index: 0,
            current_market_codes,
            scroll_position: 0.0,
            carousel_scroll_offset: 0.0,
            loading_more: false,
            square_corners,
            square_size_factor: rect_scale_factor, // Use the actual rectangle scale factor
            square_center,
            dragging_corner: None,
            screen_ratio,
            reset_rectangle_for_new_image: false,
            current_main_image_url: None,
            cached_screen_size: None,
            screen_size_failed: false,
            seen_image_names: std::collections::HashSet::new(),
            image_display_rect: None,
            // Initialize new fields
            showing_historical: false,
            market_exhausted: false,
            market_code_timestamps,
            all_data_exhausted: false,
            showing_cached: false,
            cached_page_index: 0,
            wallpaper_setter: {
                #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
                {
                    Some(Arc::new(crate::utils::DesktopWallpaperSetter::new()))
                }
                #[cfg(any(target_os = "android", target_arch = "wasm32"))]
                {
                    None
                }
            },
            screen_size_provider: None,
            // tray_logic: CalcBingimage::new().ok(), // DEPRECATED - use ViewModel
            viewmodel,
            user_mismatch_warning,
            // Menu state
            menu_open: false,
            menu_anchor_rect: None,
            menu_selected: String::new(),
            // Loading dialog state
            bing_loading_dialog_open: false,
            bing_loading_status: String::new(),
            bing_loading_progress: None,
            // Settings
            settings: Settings::default(),
            // Dialog states
            dlg_settings: DlgSettings::default(),
            dlg_about: crate::dlg_about_stt::DlgAbout::default(),
            // Installation status (desktop only)
            #[cfg(not(target_os = "android"))]
            install_status: install::check_install(),
            #[cfg(not(target_os = "android"))]
            install_dialog_open: false,
            #[cfg(not(target_os = "android"))]
            install_message: String::new(),
            #[cfg(not(target_os = "android"))]
            install_in_progress: false,
            // Update status (both desktop and Android)
            update_status: String::new(),
            update_available: false,
            update_checking: false,
            update_download_url: String::new(),
            update_current_version: String::new(),
            update_latest_version: String::new(),
            // HTTP cache
            ehttp_cache,
            // Database removed - now handled by ViewModel
            // Old carousel filter (deprecated)
            _old_carousel_filter: Some(0),
            // Track if cached image has been loaded
            cached_image_loaded: false,
            // Page navigation
            page_input: String::from("1"),

            // NEW: Carousel state (ViewModel-driven)
            carousel_filter: CarouselFilter::All,
            carousel_scroll_positions: HashMap::new(),
            carousel_pages: HashMap::new(),
            carousel_current_page: 0,
            carousel_total_count: None,
            carousel_loading: false,

            // Progressive carousel loading state
            carousel_all_images: HashMap::new(),
            carousel_loaded_images: Vec::new(),
            carousel_next_batch_index: 0,
            carousel_last_scroll_center: 0,

            // NEW: Main panel state
            selected_image_url: None,
            main_image_bytes: None,
            main_image_url: None,
            main_image_loading: false,
            crop_coords: None,
            show_crop_selector: false,
        }
    }
}

impl eframe::App for BingtrayApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Poll ViewModel events
        if let Some(ref viewmodel) = self.viewmodel {
            for event in viewmodel.poll_events() {
                use crate::viewmodel::ViewModelEvent;
                match event {
                    ViewModelEvent::ImagesLoaded { images } => {
                        log::info!("ViewModel: Loaded {} images", images.len());
                    }
                    ViewModelEvent::DownloadProgress { current, total } => {
                        log::info!("ViewModel: Download progress: {}/{}", current, total);
                    }
                    ViewModelEvent::DownloadComplete { count } => {
                        log::info!("ViewModel: Download complete: {} images", count);
                    }
                    ViewModelEvent::WallpaperSet { success } => {
                        log::info!("ViewModel: Wallpaper set: {}", success);
                    }
                    ViewModelEvent::StatusUpdated { url, status } => {
                        log::info!("ViewModel: Status updated for {}: {:?}", url, status);

                        // Invalidate carousel cache for all filters since the image status changed
                        // This ensures the carousel shows the updated state when switching filters
                        self.carousel_pages.retain(|_key, _value| false);
                        self.carousel_total_count = None;

                        // Reload the current filter's first page
                        self.load_carousel_page(0);
                    }
                    ViewModelEvent::Error { message } => {
                        log::error!("ViewModel error: {}", message);
                    }

                    // NEW: Carousel events
                    ViewModelEvent::CarouselPageLoaded { page, images, total_count } => {
                        log::info!("Carousel page {} loaded: {} images, {} total",
                                   page, images.len(), total_count);

                        // Convert BingImage to CarouselImage with proper thumbnail URLs
                        let carousel_images: Vec<CarouselImage> = images.into_iter()
                            .map(|img| {
                                // Generate base URL (original database URL)
                                let base_url = if img.url.starts_with("http") {
                                    img.url.clone()
                                } else {
                                    format!("https://bing.com{}", img.url)
                                };

                                // Create thumbnail and full URLs with size parameters
                                let separator = if base_url.contains('?') { "&" } else { "?" };
                                let thumbnail_url = format!("{}{}w=320&h=240", base_url, separator);
                                let full_url = format!("{}{}w=1920&h=1080", base_url, separator);

                                CarouselImage {
                                    title: img.title.clone(),
                                    copyright: img.copyright.clone().unwrap_or_default(),
                                    copyright_link: img.copyright_link.clone().unwrap_or_default(),
                                    base_url,  // Store original URL
                                    thumbnail_url,
                                    full_url,
                                    image_bytes: None,  // Loaded on demand
                                    status: Some(img.status),
                                }
                            })
                            .collect();

                        // For progressive loading, append to all_images instead of page cache
                        self.carousel_all_images
                            .entry(self.carousel_filter)
                            .or_insert_with(Vec::new)
                            .extend(carousel_images);

                        self.carousel_total_count = Some(total_count);

                        // Check if we need to load more pages
                        let current_loaded = self.carousel_all_images
                            .get(&self.carousel_filter)
                            .map(|v| v.len())
                            .unwrap_or(0);

                        if current_loaded < total_count {
                            // Load next page
                            let next_page = page + 1;
                            log::info!("Auto-loading next page {}: {}/{} images loaded",
                                      next_page, current_loaded, total_count);
                            self.load_carousel_page(next_page);
                        } else {
                            log::info!("All {} images loaded for filter {:?}",
                                      current_loaded, self.carousel_filter);
                            self.carousel_loading = false;
                        }
                    }

                    ViewModelEvent::MainImageLoaded { url, image_bytes, cached } => {
                        log::info!("Main image loaded: {} ({} bytes, cached: {})",
                                   url, image_bytes.len(), cached);

                        self.main_image_bytes = Some(image_bytes);
                        self.main_image_url = Some(url);  // Track which URL these bytes belong to
                        self.main_image_loading = false;
                    }

                    ViewModelEvent::MainImageRefreshed { url, image_bytes } => {
                        log::info!("Main image refreshed: {}", url);
                        // Only update if same image still selected
                        if self.selected_image_url.as_ref() == Some(&url) {
                            self.main_image_bytes = Some(image_bytes);
                            self.main_image_url = Some(url);
                        }
                    }

                    ViewModelEvent::CropCoordsSaved { url } => {
                        log::info!("Crop coords saved for: {}", url);
                    }
                }
            }
        }

        // Load initial carousel page if not loaded
        if let Some(ref viewmodel) = self.viewmodel {
            if !self.carousel_all_images.contains_key(&self.carousel_filter) && !self.carousel_loading {
                log::info!("Loading initial carousel page");
                self.carousel_loading = true;
                viewmodel.send_command(crate::viewmodel::ViewModelCommand::LoadCarouselPage {
                    filter: self.carousel_filter.to_image_status(),
                    page: 0,
                }).ok();
            }
        }

        // Load cached main panel image on first run
        if !self.cached_image_loaded {
            self.cached_image_loaded = true;
            if let Some(ref config) = self.config {
                if let Some(cached_image) = crate::utils::load_main_panel_selection(config) {
                    info!("Restoring last selected main panel image: {}", cached_image.title);

                    // Create a CarouselImage from the cached data
                    let carousel_image = CarouselImage {
                        title: cached_image.title,
                        copyright: cached_image.copyright,
                        copyright_link: cached_image.copyright_link,
                        base_url: cached_image.full_url.clone(),  // Use full_url as base for cached images
                        thumbnail_url: cached_image.thumbnail_url.clone(),
                        full_url: cached_image.full_url.clone(),
                        image_bytes: None,
                        status: cached_image.status,
                    };

                    // Set as selected image
                    self.selected_carousel_image = Some(carousel_image.clone());

                    // Fetch the full resolution image
                    let ctx_clone = ctx.clone();
                    let full_url = cached_image.full_url;

                    let (sender, promise) = Promise::new();
                    let request = ehttp::Request::get(&full_url);

                    let cache = self.ehttp_cache.clone();
                    let carousel_image_clone = carousel_image.clone();

                    let fetch_fn = move |response: Result<ehttp::Response, String>| {
                        ctx_clone.request_repaint();
                        let result = response.map(|response| {
                            if response.status != 200 {
                                error!("Failed to fetch cached full image: status={}", response.status);
                                return CarouselImage {
                                    title: carousel_image_clone.title.clone(),
                                    copyright: carousel_image_clone.copyright.clone(),
                                    copyright_link: carousel_image_clone.copyright_link.clone(),
                                    base_url: carousel_image_clone.base_url.clone(),
                                    thumbnail_url: carousel_image_clone.thumbnail_url.clone(),
                                    full_url: carousel_image_clone.full_url.clone(),
                                    image_bytes: None,
                                    status: carousel_image_clone.status.clone(),
                                };
                            }

                            let image_bytes = response.bytes.to_vec();
                            ctx_clone.include_bytes(response.url.clone(), response.bytes.clone());
                            ctx_clone.request_repaint();

                            CarouselImage {
                                title: carousel_image_clone.title.clone(),
                                copyright: carousel_image_clone.copyright.clone(),
                                copyright_link: carousel_image_clone.copyright_link.clone(),
                                base_url: carousel_image_clone.base_url.clone(),
                                thumbnail_url: carousel_image_clone.thumbnail_url.clone(),
                                full_url: carousel_image_clone.full_url.clone(),
                                image_bytes: Some(image_bytes),
                                status: carousel_image_clone.status.clone(),
                            }
                        });
                        sender.send(result);
                    };

                    if let Some(cache_ref) = cache {
                        cache_ref.fetch(request, Some(7 * 24 * 3600), fetch_fn);
                    } else {
                        ehttp::fetch(request, fetch_fn);
                    }

                    self.main_panel_promise = Some(promise);
                }
            }
        }

        // Apply theme based on settings
        self.apply_theme(ctx);

        // Check for settings toggle
        if SETTINGS_TOGGLE.swap(false, Ordering::Relaxed) {
            self.dlg_settings.open = true;
        }

        // Check for about toggle
        if ABOUT_TOGGLE.swap(false, Ordering::Relaxed) {
            self.dlg_about.open();
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            let _theme = self.get_theme();
            self.ui(ui);
        });

        // Show settings dialog
        self.dlg_settings.show(ctx, &mut self.settings);
        // Handle save and theme changes from settings dialog
        if self.dlg_settings.save_clicked {
            self.dlg_settings.save_clicked = false; // Reset flag after processing
            // TODO: save settings to file
            log::info!("Settings saved");
        }
        if let Some(theme_name) = self.dlg_settings.theme_to_apply.take() {
            // TODO: apply theme
            log::info!("Applying theme: {}", theme_name);
        }

        // Show about dialog
        self.dlg_about.show(ctx, self.update_checking, self.update_available, &self.update_status);
        // Handle check update and perform update from about dialog
        if self.dlg_about.do_check_update {
            self.check_for_update();
        }
        if self.dlg_about.do_perform_update {
            self.perform_update();
        }

        // Show install dialog (desktop only)
        #[cfg(not(target_os = "android"))]
        self.show_install_dialog(ctx);
    }
}

impl BingtrayApp {
    fn ui(&mut self, ui: &mut egui::Ui) {

        // Ensure the UI never exceeds window width
        ui.set_max_width(ui.available_width());

        // TODO: Carousel image loading disabled - CalcBingimage removed
        // This feature needs migration to ViewModel
        // The carousel view was loading from Bing API + GitHub archive using CalcBingimage
        // For now, carousel remains empty until ViewModel provides equivalent functionality
        if false {
            // Disabled block - was: Load initial images if carousel is empty
            let _ = self.carousel_images.is_empty();
            let _ = self.bing_api_promise.is_none();
        }

        // ##################### TOP APP BAR #####################
        let prev_url = self.url.clone();
        let trigger_fetch = ui_mainpanel(ui, &mut self.menu_anchor_rect, &mut self._old_carousel_filter, &mut self.carousel_scroll_offset, &mut self.page_input, &self.carousel_images);

        // Check menu toggle flag set by top app bar callback
        if MENU_TOGGLE.swap(false, Ordering::Relaxed) {
            self.menu_open = !self.menu_open;
        }

        // Show navigation menu
        self.show_navigation_menu(ui.ctx());

        // Show loading dialog
        self.show_bing_loading_dialog(ui.ctx());

        // Handle menu actions
        if MENU_SHOW_APP.swap(false, Ordering::Relaxed) {
            info!("Show App menu action - already showing app");
        }

        // Desktop-only menu actions (wallpaper operations)
        #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
        {
            if MENU_CACHE_DIR.swap(false, Ordering::Relaxed) {
                info!("Opening cache directory");
                if let Err(e) = self.open_cache_directory() {
                    error!("Failed to open cache directory: {}", e);
                }
            }

            if MENU_NEXT_MARKET.swap(false, Ordering::Relaxed) {
                info!("Setting next market wallpaper");
                if let Err(e) = self.set_next_market_wallpaper() {
                    error!("Failed to set next wallpaper: {}", e);
                }
            }

            if MENU_KEEP_CURRENT.swap(false, Ordering::Relaxed) {
                info!("Keeping current wallpaper");
                if let Err(e) = self.keep_current_wallpaper() {
                    error!("Failed to keep wallpaper: {}", e);
                }
            }

            if MENU_BLACKLIST_CURRENT.swap(false, Ordering::Relaxed) {
                info!("Blacklisting current wallpaper");
                if let Err(e) = self.blacklist_current_wallpaper() {
                    error!("Failed to blacklist wallpaper: {}", e);
                }
            }

            if MENU_RANDOM_FAVORITE.swap(false, Ordering::Relaxed) {
                info!("Setting random favorite");
                if let Err(e) = self.set_random_favorite_wallpaper() {
                    error!("Failed to set random favorite: {}", e);
                }
            }
        }

        #[cfg(not(target_os = "android"))]
        if MENU_INSTALL.swap(false, Ordering::Relaxed) {
            info!("Install/Uninstall action");
            // Close menu before operation so it updates when reopened
            self.menu_open = false;
            self.perform_install_action();
            // Request repaint to update UI immediately
            ui.ctx().request_repaint();
        }

        if MENU_QUIT.swap(false, Ordering::Relaxed) {
            info!("Quitting application");

            // Create quit signal file for tray process
            let quit_signal = std::env::temp_dir().join("bingtray_quit_signal");
            let _ = std::fs::write(&quit_signal, "quit");

            std::process::exit(0);
        }

        if trigger_fetch {
            let ctx = ui.ctx().clone();
            let (sender, promise) = Promise::new();
            let request = ehttp::Request::get(&self.url);

            // Use cache if available, otherwise fall back to direct fetch
            if let Some(cache) = &self.ehttp_cache {
                let cache_clone = cache.clone();
                cache_clone.fetch(request, Some(7 * 24 * 3600), move |response| {
                    ctx.forget_image(&prev_url);
                    ctx.request_repaint(); // wake up UI thread
                    let resource = response.map(|response| Resource::from_response(&ctx, response));
                    sender.send(resource);
                });
            } else {
                ehttp::fetch(request, move |response| {
                    ctx.forget_image(&prev_url);
                    ctx.request_repaint(); // wake up UI thread
                    let resource = response.map(|response| Resource::from_response(&ctx, response));
                    sender.send(resource);
                });
            }
            self.promise = Some(promise);
        }
        // ##################### TOP APP BAR #####################

        // ==================== NEW CAROUSEL (ViewModel-driven) ====================
        ui.add_space(10.0);

        // ==================== NEW CAROUSEL FILTER BAR ====================
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                ui.label("Filter:");

                // All filter
                if ui.selectable_label(
                    self.carousel_filter == CarouselFilter::All,
                    CarouselFilter::All.label()
                ).clicked() {
                    self.change_filter(CarouselFilter::All);
                }

                // Favorite filter
                if ui.selectable_label(
                    self.carousel_filter == CarouselFilter::Favorite,
                    CarouselFilter::Favorite.label()
                ).clicked() {
                    self.change_filter(CarouselFilter::Favorite);
                }

                // Blacklisted filter
                if ui.selectable_label(
                    self.carousel_filter == CarouselFilter::Blacklisted,
                    CarouselFilter::Blacklisted.label()
                ).clicked() {
                    self.change_filter(CarouselFilter::Blacklisted);
                }

                // Unprocessed filter
                if ui.selectable_label(
                    self.carousel_filter == CarouselFilter::Unprocessed,
                    CarouselFilter::Unprocessed.label()
                ).clicked() {
                    self.change_filter(CarouselFilter::Unprocessed);
                }

                ui.add_space(10.0);

                // Show count of loaded images for current filter
                if let Some(images) = self.carousel_all_images.get(&self.carousel_filter) {
                    ui.label(format!("({} images)", images.len()));
                }

                // Loading indicator
                if self.carousel_loading {
                    ui.spinner();
                }
            });

            ui.add_space(5.0);

            // ==================== PROGRESSIVE CAROUSEL ====================
            // Initialize carousel on first load or filter change
            if self.carousel_loaded_images.is_empty() {
                if let Some(all_images) = self.carousel_all_images.get(&self.carousel_filter) {
                    if !all_images.is_empty() {
                        self.load_initial_carousel();
                    }
                }
            }

            // Check scroll position and load more if needed
            let scroll_center_index = self.get_carousel_scroll_center_index();
            if scroll_center_index != self.carousel_last_scroll_center {
                if self.should_load_more_carousel(scroll_center_index) {
                    log::info!("🔄 Scroll threshold reached at index {}, loading more...", scroll_center_index);
                    self.load_next_carousel_batch();
                }
                self.carousel_last_scroll_center = scroll_center_index;
            }

            let use_new_carousel = !self.carousel_loaded_images.is_empty();

            if use_new_carousel {
                // Render progressive carousel
                // Include item count in id_salt to force widget recreation when items change
                let carousel_id = format!("progressive_carousel_{}", self.carousel_loaded_images.len());
                let mut carousel_widget = carousel(&mut self.carousel_scroll_offset)
                    .id_salt(carousel_id)
                    .item_extent(200.0)
                    .shrink_extent(120.0)
                    .height(180.0)
                    .item_snapping(true);

                let num_items = self.carousel_loaded_images.len();
                for (idx, carousel_img) in self.carousel_loaded_images.iter().enumerate() {
                    let thumbnail_url = carousel_img.thumbnail_url.clone();
                    let title = carousel_img.title.clone();
                    let base_url = carousel_img.base_url.clone();

                    carousel_widget = carousel_widget.item(Box::new(move |ui: &mut egui::Ui, _rect| {
                        ui.vertical_centered(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(0.0, 2.0);

                            // Image thumbnail
                            let placeholder = egui::Image::from_uri(&thumbnail_url)
                                .fit_to_exact_size(egui::vec2(180.0, 120.0))
                                .sense(Sense::click());

                            let response = ui.add(placeholder);

                            if response.clicked() {
                                log::info!("Carousel item {} clicked: {}", idx, title);
                                ui.ctx().data_mut(|d| {
                                    d.insert_temp(egui::Id::new("carousel_clicked_url"), base_url.clone());
                                });
                            }

                            // Title only (no status icons)
                            ui.set_max_width(180.0);
                            ui.label(egui::RichText::new(&title)
                                .text_style(egui::TextStyle::Body)
                                .size(14.0));
                        });
                    }));
                }
                log::info!("🎨 Rendered carousel: {} items (scroll center: {})", num_items, scroll_center_index);

                ui.add(carousel_widget);

                // Check for carousel clicks
                if let Some(clicked_url) = ui.ctx().data(|d| {
                    d.get_temp::<String>(egui::Id::new("carousel_clicked_url"))
                }) {
                    ui.ctx().data_mut(|d| {
                        d.remove::<String>(egui::Id::new("carousel_clicked_url"));
                    });

                    // Load image in main panel
                    self.selected_image_url = Some(clicked_url.clone());
                    self.main_image_loading = true;

                    if let Some(ref viewmodel) = self.viewmodel {
                        viewmodel.send_command(crate::viewmodel::ViewModelCommand::LoadMainImage {
                            url: clicked_url,
                        }).ok();
                    }
                }

                // Progressive loading is handled above - no need for lazy loading logic here

                // Save scroll position
                self.carousel_scroll_positions.insert(
                    self.carousel_filter,
                    self.carousel_scroll_offset
                );

                // ==================== MAIN PANEL (Using old working code) ====================
                ui.add_space(20.0);
                ui.separator();
                ui.add_space(10.0);

                // Transfer ViewModel data to main_panel_image for compatibility with old code
                // Only recreate if the URL changed (avoid overwriting status changes)
                if let Some(ref image_bytes) = self.main_image_bytes {
                    if let Some(ref url) = self.main_image_url {
                        let should_recreate = self.main_panel_image.as_ref()
                            .map(|img| img.base_url != *url)
                            .unwrap_or(true);

                        if should_recreate {
                            // Find metadata from carousel using base_url
                            if let Some(carousel_img) = self.carousel_loaded_images.iter().find(|img| img.base_url == *url) {
                                // Create/update main_panel_image from ViewModel data
                                self.main_panel_image = Some(CarouselImage {
                                    title: carousel_img.title.clone(),
                                    copyright: carousel_img.copyright.clone(),
                                    copyright_link: carousel_img.copyright_link.clone(),
                                    base_url: carousel_img.base_url.clone(),
                                    thumbnail_url: carousel_img.thumbnail_url.clone(),
                                    full_url: carousel_img.full_url.clone(),
                                    image_bytes: Some(image_bytes.clone()),
                                    status: carousel_img.status.clone(),
                                });
                            }
                        } else {
                            // Just update the image bytes without overwriting metadata
                            if let Some(ref mut panel_img) = self.main_panel_image {
                                panel_img.image_bytes = Some(image_bytes.clone());
                            }
                        }
                    }
                }

                // Render main panel using old working code
                let has_main_image = self.main_panel_image.is_some()
                    && self.main_panel_image.as_ref().unwrap().image_bytes.is_some();

                if has_main_image {
                    let main_image = self.main_panel_image.as_ref().unwrap().clone();

                    // Title and status toggles
                    // Use responsive layout: horizontal for wide screens, vertical for narrow
                    let total_available_width = ui.available_width();
                    let use_horizontal = total_available_width >= 900.0;

                    // Get current status (needed for both layouts)
                    let mut is_favorite = main_image.status.as_ref().map(|s| s == "keepfavorite").unwrap_or(false);
                    let mut is_blacklisted = main_image.status.as_ref().map(|s| s == "blacklisted").unwrap_or(false);
                    let base_url = main_image.base_url.clone();

                    if use_horizontal {
                        // Wide screen: horizontal layout with title on left, toggles on right
                        ui.horizontal(|ui| {
                            let button_area_width = 250.0;
                            let title_max_width = (total_available_width - button_area_width).max(100.0);

                            // Title
                            ui.allocate_ui_with_layout(
                                egui::vec2(title_max_width, ui.available_height()),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.label(&main_image.title);
                                }
                            );

                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {

                            // Blacklist switch
                            let blacklist_switch = switch(&mut is_blacklisted)
                                .with_icons(ICON_BLOCK, ICON_BLOCK)
                                .show_track_outline(true);
                            if ui.add(blacklist_switch).changed() {
                                if let Some(ref viewmodel) = self.viewmodel {
                                    let new_status = if is_blacklisted {
                                        // Set to blacklisted
                                        viewmodel.send_command(
                                            crate::viewmodel::ViewModelCommand::BlacklistImage { url: base_url.clone() }
                                        ).ok();
                                        "blacklisted"
                                    } else {
                                        // Remove blacklist (back to unprocessed)
                                        viewmodel.send_command(
                                            crate::viewmodel::ViewModelCommand::UnmarkImage { url: base_url.clone() }
                                        ).ok();
                                        "unprocessed"
                                    };

                                    // Update local main panel status
                                    if let Some(ref mut panel_img) = self.main_panel_image {
                                        panel_img.status = Some(new_status.to_string());
                                    }

                                    // Invalidate carousel cache and reload to reflect status change
                                    self.carousel_all_images.clear();
                                    self.carousel_loaded_images.clear();
                                    self.carousel_next_batch_index = 0;
                                    self.carousel_total_count = None;
                                    self.load_carousel_page(0);
                                }
                            }
                            ui.label(tr!("switch-blacklist"));

                            ui.add_space(10.0);

                            // Favorite switch
                            let favorite_switch = switch(&mut is_favorite)
                                .with_icons(ICON_STAR, ICON_STAR_OUTLINE)
                                .show_track_outline(true);
                            if ui.add(favorite_switch).changed() {
                                if let Some(ref viewmodel) = self.viewmodel {
                                    let new_status = if is_favorite {
                                        // Set to favorite
                                        viewmodel.send_command(
                                            crate::viewmodel::ViewModelCommand::ToggleFavorite { url: base_url.clone() }
                                        ).ok();
                                        "keepfavorite"
                                    } else {
                                        // Remove favorite
                                        viewmodel.send_command(
                                            crate::viewmodel::ViewModelCommand::ToggleFavorite { url: base_url.clone() }
                                        ).ok();
                                        "unprocessed"
                                    };

                                    // Update local main panel status
                                    if let Some(ref mut panel_img) = self.main_panel_image {
                                        panel_img.status = Some(new_status.to_string());
                                    }

                                    // Invalidate carousel cache and reload to reflect status change
                                    self.carousel_all_images.clear();
                                    self.carousel_loaded_images.clear();
                                    self.carousel_next_batch_index = 0;
                                    self.carousel_total_count = None;
                                    self.load_carousel_page(0);
                                }
                            }
                            ui.label(tr!("switch-favorite"));
                        });
                    });
                    } else {
                        // Narrow screen: vertical layout with title on top, toggles below
                        ui.vertical(|ui| {
                            // Title (full width, wrapping enabled)
                            ui.label(&main_image.title);

                            ui.add_space(5.0);

                            // Toggles row
                            ui.horizontal(|ui| {
                                // Favorite switch
                                let favorite_switch = switch(&mut is_favorite)
                                    .with_icons(ICON_STAR, ICON_STAR_OUTLINE)
                                    .show_track_outline(true);
                                if ui.add(favorite_switch).changed() {
                                    if let Some(ref viewmodel) = self.viewmodel {
                                        let new_status = if is_favorite {
                                            viewmodel.send_command(
                                                crate::viewmodel::ViewModelCommand::ToggleFavorite { url: base_url.clone() }
                                            ).ok();
                                            "keepfavorite"
                                        } else {
                                            viewmodel.send_command(
                                                crate::viewmodel::ViewModelCommand::ToggleFavorite { url: base_url.clone() }
                                            ).ok();
                                            "unprocessed"
                                        };

                                        if let Some(ref mut panel_img) = self.main_panel_image {
                                            panel_img.status = Some(new_status.to_string());
                                        }

                                        self.carousel_all_images.clear();
                                        self.carousel_loaded_images.clear();
                                        self.carousel_next_batch_index = 0;
                                        self.carousel_total_count = None;
                                        self.load_carousel_page(0);
                                    }
                                }
                                ui.label(tr!("switch-favorite"));

                                ui.add_space(10.0);

                                // Blacklist switch
                                let blacklist_switch = switch(&mut is_blacklisted)
                                    .with_icons(ICON_BLOCK, ICON_BLOCK)
                                    .show_track_outline(true);
                                if ui.add(blacklist_switch).changed() {
                                    if let Some(ref viewmodel) = self.viewmodel {
                                        let new_status = if is_blacklisted {
                                            viewmodel.send_command(
                                                crate::viewmodel::ViewModelCommand::BlacklistImage { url: base_url.clone() }
                                            ).ok();
                                            "blacklisted"
                                        } else {
                                            viewmodel.send_command(
                                                crate::viewmodel::ViewModelCommand::UnmarkImage { url: base_url.clone() }
                                            ).ok();
                                            "unprocessed"
                                        };

                                        if let Some(ref mut panel_img) = self.main_panel_image {
                                            panel_img.status = Some(new_status.to_string());
                                        }

                                        self.carousel_all_images.clear();
                                        self.carousel_loaded_images.clear();
                                        self.carousel_next_batch_index = 0;
                                        self.carousel_total_count = None;
                                        self.load_carousel_page(0);
                                    }
                                }
                                ui.label(tr!("switch-blacklist"));
                            });
                        });
                    }

                    // Copyright
                    if !main_image.copyright.is_empty() {
                        ui.label(&main_image.copyright);
                    }

                    // Wallpaper buttons
                    ui.horizontal(|ui| {
                        // Normal wallpaper button
                        if ui.button(tr!("button-set-wallpaper")).clicked() {
                            if let Some(bytes) = &main_image.image_bytes {
                                let image_data = bytes.clone();
                                let setter = self.wallpaper_setter.clone();
                                std::thread::spawn(move || {
                                    if let Some(setter) = setter {
                                        let _ = setter.set_wallpaper_from_bytes(&image_data);
                                    }
                                });
                            }
                        }

                        // Cropped wallpaper button
                        if ui.button(tr!("button-set-cropped-wallpaper")).clicked() {
                            if let Some(bytes) = &main_image.image_bytes {
                                // Use square_corners for crop - transform from display to bitmap coordinates
                                let crop_rect = {
                                    let (bitmap_width, bitmap_height) = if let Ok(reader) = image::ImageReader::new(std::io::Cursor::new(bytes))
                                        .with_guessed_format()
                                    {
                                        if let Ok(img) = reader.decode() {
                                            (img.width() as i32, img.height() as i32)
                                        } else {
                                            (1920, 1080)
                                        }
                                    } else {
                                        (1920, 1080)
                                    };

                                    if let Some(display_rect) = self.image_display_rect {
                                        // Transform coordinates from display space to bitmap space
                                        let display_width = display_rect.width();
                                        let display_height = display_rect.height();

                                        // Calculate the actual image dimensions as displayed (considering aspect ratio)
                                        let image_aspect_ratio = bitmap_width as f32 / bitmap_height as f32;
                                        let display_aspect_ratio = display_width / display_height;

                                        // Determine actual image display area within the display_rect
                                        let (actual_img_width, actual_img_height) = if image_aspect_ratio > display_aspect_ratio {
                                            // Image is wider - letterboxed top/bottom
                                            let actual_width = display_width;
                                            let actual_height = display_width / image_aspect_ratio;
                                            (actual_width, actual_height)
                                        } else {
                                            // Image is taller - letterboxed left/right
                                            let actual_height = display_height;
                                            let actual_width = display_height * image_aspect_ratio;
                                            (actual_width, actual_height)
                                        };

                                        // Convert square corners from display coordinates to image display coordinates
                                        let img_relative_top_left_x = self.square_corners[0].x;
                                        let img_relative_top_left_y = self.square_corners[0].y;
                                        let img_relative_bottom_right_x = self.square_corners[2].x;
                                        let img_relative_bottom_right_y = self.square_corners[2].y;

                                        // Clamp coordinates to image display area
                                        let clamped_top_left_x = img_relative_top_left_x.max(0.0).min(actual_img_width);
                                        let clamped_top_left_y = img_relative_top_left_y.max(0.0).min(actual_img_height);
                                        let clamped_bottom_right_x = img_relative_bottom_right_x.max(0.0).min(actual_img_width);
                                        let clamped_bottom_right_y = img_relative_bottom_right_y.max(0.0).min(actual_img_height);

                                        // Convert to relative coordinates within the actual image area (0.0 to 1.0)
                                        let rel_left = if actual_img_width > 0.0 { clamped_top_left_x / actual_img_width } else { 0.0 };
                                        let rel_top = if actual_img_height > 0.0 { clamped_top_left_y / actual_img_height } else { 0.0 };
                                        let rel_right = if actual_img_width > 0.0 { clamped_bottom_right_x / actual_img_width } else { 1.0 };
                                        let rel_bottom = if actual_img_height > 0.0 { clamped_bottom_right_y / actual_img_height } else { 1.0 };

                                        // Convert relative coordinates to bitmap pixel coordinates
                                        let left = ((rel_left * bitmap_width as f32).max(0.0)).min(bitmap_width as f32 - 1.0) as i32;
                                        let top = ((rel_top * bitmap_height as f32).max(0.0)).min(bitmap_height as f32 - 1.0) as i32;
                                        let right = ((rel_right * bitmap_width as f32).max(0.0)).min(bitmap_width as f32) as i32;
                                        let bottom = ((rel_bottom * bitmap_height as f32).max(0.0)).min(bitmap_height as f32) as i32;

                                        // Ensure coordinates are valid
                                        let left = left.max(0).min(bitmap_width - 1);
                                        let top = top.max(0).min(bitmap_height - 1);
                                        let right = right.max(left + 1).min(bitmap_width);
                                        let bottom = bottom.max(top + 1).min(bitmap_height);

                                        info!("Desktop crop: display {}x{}, bitmap {}x{}, crop ({},{} {}x{})",
                                              display_width, display_height, bitmap_width, bitmap_height,
                                              left, top, right - left, bottom - top);

                                        Some((left, top, right, bottom))
                                    } else {
                                        None
                                    }
                                };

                                let image_data = bytes.clone();
                                let final_image_data = if let Some((left, top, right, bottom)) = crop_rect {
                                    if let Ok(reader) = image::ImageReader::new(std::io::Cursor::new(&image_data))
                                        .with_guessed_format()
                                    {
                                        if let Ok(mut img) = reader.decode() {
                                            let cropped = img.crop(
                                                left as u32,
                                                top as u32,
                                                (right - left) as u32,
                                                (bottom - top) as u32
                                            );
                                            let mut output = Vec::new();
                                            if cropped.write_to(&mut std::io::Cursor::new(&mut output), image::ImageFormat::Jpeg).is_ok() {
                                                output
                                            } else {
                                                image_data
                                            }
                                        } else {
                                            image_data
                                        }
                                    } else {
                                        image_data
                                    }
                                } else {
                                    image_data
                                };

                                let setter = self.wallpaper_setter.clone();
                                std::thread::spawn(move || {
                                    if let Some(setter) = setter {
                                        let _ = setter.set_wallpaper_from_bytes(&final_image_data);
                                    }
                                });
                            }
                        }

                        // More info button - always show if we have a title
                        if !main_image.title.is_empty() {
                            if ui.button(tr!("button-more-info")).clicked() {
                                let info_url = if !main_image.copyright_link.is_empty() {
                                    // Clean up existing copyright_link
                                    let mut url = main_image.copyright_link.clone();
                                    // Remove filters parameter
                                    if let Some(pos) = url.find("&filters=") {
                                        url = url[..pos].to_string();
                                    }
                                    // Add "bing wallpaper" to search query if it's a Bing search URL
                                    if url.contains("bing.com") && url.contains("?q=") {
                                        url = url.replace("?q=", "?q=bing+wallpaper+");
                                    }
                                    url
                                } else {
                                    // Create Bing search URL from title
                                    let search_query = format!("{}, bing wallpaper", main_image.title);
                                    let encoded_query = search_query.replace(' ', "+");
                                    format!("https://www.bing.com/search?q={}", encoded_query)
                                };

                                if let Some(resolved_url) = Self::resolve_url(&info_url) {
                                    #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
                                    {
                                        let _ = opener::open(&resolved_url);
                                    }
                                    #[cfg(any(target_os = "android", target_arch = "wasm32"))]
                                    {
                                        log::info!("Would open URL (not implemented on this platform): {}", resolved_url);
                                    }
                                }
                            }
                        }
                    });

                    // Update screen ratio
                    self.update_screen_ratio(ui);

                    // Display image with crop overlay (ALWAYS shown)
                    if let Some(image_bytes) = &main_image.image_bytes {
                        let available_width = ui.available_width();
                        let target_height = available_width * 9.0 / 16.0;
                        let image_widget = egui::Image::from_bytes(
                            format!("bytes://main_panel_image_{}", main_image.full_url),
                            image_bytes.clone()
                        ).fit_to_exact_size(egui::Vec2::new(available_width, target_height));

                        let image_response = ui.add(image_widget);
                        let overlay_rect = image_response.rect;
                        self.image_display_rect = Some(overlay_rect);

                        // Reset rectangle for new image
                        if self.reset_rectangle_for_new_image {
                            let (actual_screen_width, actual_screen_height) = self.get_actual_screen_size();
                            let actual_screen_size = Vec2::new(actual_screen_width, actual_screen_height);
                            self.initialize_rectangle_for_image(overlay_rect, actual_screen_size);
                            self.reset_rectangle_for_new_image = false;
                        }

                        // Render crop square overlay (ALWAYS shown)
                        ui.scope_builder(
                            egui::UiBuilder::new().max_rect(overlay_rect),
                            |ui| {
                                self.render_square_shape(ui, overlay_rect);
                            }
                        );
                    }
                } else if self.main_image_loading {
                    ui.centered_and_justified(|ui| {
                        ui.spinner();
                        ui.label("Loading image...");
                    });
                } else {
                    ui.centered_and_justified(|ui| {
                        ui.label("Click an image from the carousel above to view");
                    });
                }
            } else if self.carousel_loading {
                // Show loading state while initial page loads
                ui.centered_and_justified(|ui| {
                    ui.add_space(40.0);
                    ui.spinner();
                    ui.label("Loading carousel images...");
                    ui.add_space(40.0);
                });
            } else if self.carousel_total_count == Some(0) {
                // Database is empty
                ui.centered_and_justified(|ui| {
                    ui.add_space(40.0);
                    ui.label("No images in database.");
                    ui.label("Use the menu (☰) → 'Download & Set Next Wallpaper' to fetch images.");
                    ui.add_space(40.0);
                });
            }

        // ==================== OLD CAROUSEL (Fallback/Legacy) ====================
        // Only show old carousel if old carousel_images vector has data
        if !self.carousel_images.is_empty() {
            trace!("Rendering old fallback carousel with {} images", self.carousel_images.len());

            // Filter carousel images based on selected filter
            let filtered_images: Vec<(usize, &CarouselImage)> = self.carousel_images
                .iter()
                .enumerate()
                .filter(|(_, img)| {
                    match self._old_carousel_filter {
                        Some(0) => true, // All images
                        Some(1) => img.status.as_ref().map(|s| s == "keepfavorite").unwrap_or(false), // Keep Favorite
                        Some(2) => img.status.as_ref().map(|s| s == "blacklisted").unwrap_or(false), // Blacklisted
                        Some(3) => img.status.as_ref().map(|s| s == "unprocessed").unwrap_or(false), // Unprocessed
                        _ => true, // Default to all if filter is None
                    }
                })
                .collect();

            let mut carousel_widget = carousel(&mut self.carousel_scroll_offset)
                .id_salt("bing_carousel")
                .item_extent(200.0)
                .shrink_extent(120.0)
                .height(180.0)  // Increased height for wrapped text
                .item_snapping(true);

            // Add carousel items from filtered carousel_images
            for (idx, carousel_img) in filtered_images.iter() {
                let idx = *idx; // Dereference the index
                let thumbnail_url = carousel_img.thumbnail_url.clone();
                let title = carousel_img.title.clone();
                let full_url = carousel_img.full_url.clone();
                let status = carousel_img.status.clone();
                let image_bytes = carousel_img.image_bytes.clone();

                carousel_widget = carousel_widget.item(Box::new(move |ui: &mut egui::Ui, _rect| {
                    ui.vertical_centered(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(0.0, 2.0);  // Reduce vertical spacing

                        // Display image thumbnail with click sensing
                        // Use pre-downloaded bytes if available, otherwise try URI
                        let image = if let Some(ref bytes) = image_bytes {
                            Image::from_bytes(format!("bytes://{}", thumbnail_url), bytes.clone())
                                .fit_to_exact_size(egui::vec2(180.0, 120.0))
                                .sense(Sense::click())
                        } else {
                            Image::from_uri(&thumbnail_url)
                                .fit_to_exact_size(egui::vec2(180.0, 120.0))
                                .sense(Sense::click())
                        };

                        let response = ui.add(image);

                        if response.clicked() {
                            info!("Carousel item {} clicked: {}", idx, title);
                            // Store clicked index in egui's persistent state
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(egui::Id::new("carousel_clicked_index"), idx);
                                d.insert_temp(egui::Id::new("carousel_clicked_url"), full_url.clone());
                            });
                        }

                        // Show status icon and title with text wrapping
                        if let Some(ref status_str) = status {
                            let status_icon = match status_str.as_str() {
                                "unprocessed" => egui_material3::noto_emoji::SPARKLES,
                                "keepfavorite" => egui_material3::noto_emoji::HEAVY_BLACK_HEART,
                                "blacklisted" => egui_material3::noto_emoji::CROSS_MARK,
                                _ => "",
                            };
                            trace!("Rendering carousel item {} with status: {} -> icon: {}", idx, status_str, status_icon);
                            if !status_icon.is_empty() {
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);  // Minimal spacing
                                    if ui.add(icon_button_filled(status_icon.to_string())).clicked() {
                                        trace!("Status icon clicked for carousel item {}", idx);
                                    }
                                    // Use available width for text wrapping
                                    ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                                        ui.set_max_width(150.0);  // Constrain width to force wrapping
                                        ui.label(egui::RichText::new(&title).text_style(egui::TextStyle::Body).size(15.0));
                                    });
                                });
                            } else {
                                ui.set_max_width(180.0);
                                ui.label(egui::RichText::new(&title).text_style(egui::TextStyle::Body).size(15.0));
                            }
                        } else {
                            ui.set_max_width(180.0);
                            ui.label(egui::RichText::new(&title).text_style(egui::TextStyle::Body).size(15.0));
                            trace!("Carousel item {} has no status", idx);
                        }
                    });
                }));
            }

            let _carousel_response = ui.add(carousel_widget);

            // Handle carousel click after rendering - check egui state
            let clicked_data = ui.ctx().data(|d| {
                let idx = d.get_temp::<usize>(egui::Id::new("carousel_clicked_index"));
                let url = d.get_temp::<String>(egui::Id::new("carousel_clicked_url"));
                (idx, url)
            });

            if let (Some(idx), Some(clicked_url)) = clicked_data {
                // Clear the clicked state immediately
                ui.ctx().data_mut(|d| {
                    d.remove::<usize>(egui::Id::new("carousel_clicked_index"));
                    d.remove::<String>(egui::Id::new("carousel_clicked_url"));
                });

                if let Some(carousel_image) = self.carousel_images.get(idx) {
                    if carousel_image.full_url == clicked_url {
                        info!("Processing click on carousel image {}: {}", idx, carousel_image.title);
                        self.selected_carousel_image = Some(carousel_image.clone());

                        // Save the selection to cache for persistence
                        if let Some(ref config) = self.config {
                            if let Err(e) = crate::utils::save_main_panel_selection(
                                config,
                                &carousel_image.title,
                                &carousel_image.copyright,
                                &carousel_image.copyright_link,
                                &carousel_image.thumbnail_url,
                                &carousel_image.full_url,
                                carousel_image.status.clone(),
                            ) {
                                warn!("Failed to save main panel selection to cache: {}", e);
                            }
                        }

                        // Check if we already have this high-res image cached
                        if let Some(cached_image) = self.image_cache.get(&carousel_image.full_url) {
                            info!("Using cached high-res image for: {}", carousel_image.title);
                            self.main_panel_image = Some(cached_image.clone());
                            self.reset_rectangle_for_new_image = true;
                        } else {
                            // Fetch full resolution image for main panel
                            self.main_panel_promise = None;
                            let ctx = ui.ctx().clone();
                            let full_url = carousel_image.full_url.clone();
                            let carousel_image_clone = carousel_image.clone();

                            info!("Fetching full resolution image for main panel: {}", full_url);

                            let (sender, promise) = Promise::new();
                            let request = ehttp::Request::get(&full_url);

                            // Use cache if available
                            let cache = self.ehttp_cache.clone();
                            let fetch_fn = move |response: Result<ehttp::Response, String>| {
                                ctx.request_repaint();
                                let result = response.map(|response| {
                                    info!("Received full image response: status={}, size={} bytes", response.status, response.bytes.len());

                                    if response.status != 200 {
                                        error!("Failed to fetch full image: status={}", response.status);
                                        return CarouselImage {
                                            title: carousel_image_clone.title.clone(),
                                            copyright: carousel_image_clone.copyright.clone(),
                                            copyright_link: carousel_image_clone.copyright_link.clone(),
                                            base_url: carousel_image_clone.base_url.clone(),
                                            thumbnail_url: carousel_image_clone.thumbnail_url.clone(),
                                            full_url: carousel_image_clone.full_url.clone(),
                                            image_bytes: None,
                                            status: carousel_image_clone.status.clone(),
                                        };
                                    }

                                    let image_bytes = response.bytes.to_vec();
                                    ctx.include_bytes(response.url.clone(), response.bytes.clone());
                                    ctx.request_repaint();

                                    CarouselImage {
                                        title: carousel_image_clone.title.clone(),
                                        copyright: carousel_image_clone.copyright.clone(),
                                        copyright_link: carousel_image_clone.copyright_link.clone(),
                                        base_url: carousel_image_clone.base_url.clone(),
                                        thumbnail_url: carousel_image_clone.thumbnail_url.clone(),
                                        full_url: carousel_image_clone.full_url.clone(),
                                        image_bytes: Some(image_bytes),
                                        status: carousel_image_clone.status.clone(),
                                    }
                                });
                                sender.send(result);
                            };

                            if let Some(cache) = cache {
                                cache.fetch(request, Some(7 * 24 * 3600), fetch_fn);
                            } else {
                                ehttp::fetch(request, fetch_fn);
                            }

                            self.main_panel_promise = Some(promise);
                        }
                    }
                }
            }

            // Check if we need to load more images when scrolling to the right
            // Calculate total content width and trigger threshold
            // IMPORTANT: Use filtered_images.len() not carousel_images.len()
            // because the carousel widget scrolls based on filtered images
            let item_extent = 200.0;
            let total_content_width = filtered_images.len() as f32 * item_extent;
            let viewport_width = ui.available_width();

            // Maximum scroll position is total_content_width minus viewport
            let max_scroll = (total_content_width - viewport_width).max(0.0);

            // Trigger when within 400px of the right edge
            let trigger_threshold = 400.0;
            let scroll_trigger_point = (max_scroll - trigger_threshold).max(0.0);

            // Only load more if:
            // 1. Content overflows viewport (max_scroll > 0)
            // 2. User has scrolled close to the end
            // 3. Not already loading
            // 4. Have at least 8 images already (use total images, not filtered)
            let content_overflows = total_content_width > viewport_width;

            if content_overflows && self.carousel_scroll_offset >= scroll_trigger_point && !self.loading_more && self.carousel_images.len() >= 8 {
                info!("📍 CAROUSEL: Scrolled to right end (offset: {:.0}, trigger: {:.0}), loading more images",
                      self.carousel_scroll_offset, scroll_trigger_point);
                info!("📊 CAROUSEL: Current state - {} images loaded, loading_more: {}",
                      self.carousel_images.len(), self.loading_more);

                self.loading_more = true;

                if self.showing_historical {
                    // Load next historical page or fall back to market images
                    info!("🔄 CAROUSEL: Starting historical image load process");

                    // Open loading dialog
                    self.bing_loading_dialog_open = true;
                    self.bing_loading_status = tr!("status-fetching-images").to_string();

                    // Fetch next page of historical images
                    let ctx = ui.ctx().clone();
                    let (sender, promise) = Promise::new();
                    let market_code = if !self.current_market_codes.is_empty() {
                        self.current_market_codes[0].clone()
                    } else {
                        "en-US".to_string()
                    };
                    let current_count = self.carousel_images.len();

                    info!("🌍 CAROUSEL: Using market code: {}, current offset: {}", market_code, current_count);

                    std::thread::spawn(move || {
                        info!("🧵 THREAD: Background thread started for image loading - DISABLED (CalcBingimage removed)");
                        // TODO: Implement using ViewModel
                        let bing_images: Result<Vec<crate::BingImage>, String> = Ok(Vec::new());
                        ctx.request_repaint();
                        sender.send(bing_images);
                        info!("📤 THREAD: Empty result sent (carousel disabled)");
                    });

                    self.bing_api_promise = Some(promise);
                    info!("✅ CAROUSEL: Promise created and stored, waiting for completion");
                }
            }

            ui.add_space(10.0);
        }
        // ##################### Carousel Image Bar #####################

        // ######################## Main Image ##########################

        // Handle main panel promise completion
        if let Some(main_promise) = &self.main_panel_promise {
            if let Some(result) = main_promise.ready() {
                match result {
                    Ok(full_res_image) => {
                        info!("Main panel high-res image loaded successfully");
                        // Update the main panel image
                        self.main_panel_image = Some(full_res_image.clone());
                        // Cache the high-res image
                        self.image_cache.insert(full_res_image.full_url.clone(), full_res_image.clone());
                        // Save to persistent cache for app restart
                        if let Some(ref config) = self.config {
                            if let Err(e) = crate::utils::save_main_panel_selection(
                                config,
                                &full_res_image.title,
                                &full_res_image.copyright,
                                &full_res_image.copyright_link,
                                &full_res_image.thumbnail_url,
                                &full_res_image.full_url,
                                full_res_image.status.clone(),
                            ) {
                                warn!("Failed to save main panel selection to cache: {}", e);
                            }
                        }
                        // Reset rectangle size based on new image
                        self.reset_rectangle_for_new_image = true;
                        // Clear the promise
                        self.main_panel_promise = None;
                        ui.ctx().request_repaint();
                    }
                    Err(e) => {
                        error!("Failed to load main panel high-res image: {}", e);
                        self.main_panel_promise = None;
                    }
                }
            }
        }

        // ######################## Main Image ##########################

        // Handle Bing API promise completion
        let bing_api_result = if let Some(bing_promise) = &self.bing_api_promise {
            trace!("Checking Bing API promise...");
            bing_promise.ready().cloned()
        } else {
            None
        };
        
        if let Some(result) = bing_api_result {
            info!("🎉 PROMISE: === Bing API promise completed ===");
            match result {
                Ok(bing_images) => {
                    info!("📦 PROMISE: Received {} images from background thread", bing_images.len());
                    info!("📊 PROMISE: Current carousel has {} images before adding new ones", self.carousel_images.len());

                    for (i, img) in bing_images.iter().enumerate() {
                        info!("   Image {}: title='{}', url='{}'", i, img.title, img.url);
                    }

                    // Clear the Bing API promise immediately to re-enable the button
                    self.bing_api_promise = None;
                    info!("✅ PROMISE: Cleared promise, ready for next load");

                    // Reset historical page to 3 after INITIAL load only (16 images = 8 Bing + 8 historical)
                    // This ensures subsequent scrolling starts from page 3 instead of repeating pages 0-2
                    // Don't reset for scroll loads (which have only 3 images)
                    #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
                    if bing_images.len() > 10 {  // Initial load has 16 images, scroll loads have 3
                        // TODO: Reset historical page after initial load
                        // DISABLED - tray_logic removed
                    }

                    // Close loading dialog and clear progress
                    self.bing_loading_dialog_open = false;
                    self.bing_loading_progress = None;

                    // Reset loading_more only if we got images
                    // If we got 0 images, keep loading_more=true to prevent infinite re-triggering
                    if !bing_images.is_empty() {
                        self.loading_more = false;
                        info!("🔓 PROMISE: Reset loading_more flag, ready for next scroll trigger");
                    } else {
                        warn!("⚠️  PROMISE: Received 0 images, keeping loading_more=true to prevent retry");
                    }

                    // Force immediate screen update
                    ui.ctx().request_repaint();

                    // Process each image from the Bing API response
                    // Images are fetched async, but egui decodes them sync on main thread
                    info!("➕ PROMISE: Processing {} images to add to carousel...", bing_images.len());
                    for bing_image in bing_images {
                            // Use bingtray-core functions for URL handling
                            let base_url = if bing_image.url.starts_with("http") {
                                bing_image.url.clone()
                            } else {
                                format!("https://bing.com{}", bing_image.url)
                            };
                            
                            // Create thumbnail and full URLs using the same method as core
                            let separator = if base_url.contains('?') { "&" } else { "?" };
                            let thumbnail_url = format!("{}{}w=320&h=240", base_url, separator);
                            let full_url = format!("{}{}w=1920&h=1080", base_url, separator);
                            
                            info!("Base URL: {}", base_url);
                            info!("Thumbnail URL: {}", thumbnail_url);
                            info!("Full URL: {}", full_url);
                            
                            // Extract display name using bingtray-core method
                            let display_name = bing_image.url
                                .split("th?id=")
                                .nth(1)
                                .and_then(|s| s.split('_').next())
                                .unwrap_or(&bing_image.title)
                                .to_string();
                            
                            // Skip duplicate images based on display name (e.g., OHR_AdelieWPD, OHR_AileyUptown)
                            let image_name = display_name.replace("OHR.", "");
                            if self.seen_image_names.contains(&image_name) {
                                info!("Skipping duplicate image: {}", image_name);
                                continue;
                            }
                            self.seen_image_names.insert(image_name.clone());
                            
                            let display_title = if bing_image.title == "Info" || bing_image.title.is_empty() {
                                sanitize_filename(&display_name).replace("OHR.", "").replace("_", " ")
                            } else {
                                bing_image.title.clone()
                            };
                            
                            // Helper function to URL encode text for query parameters
                            // Encodes UTF-8 bytes properly for non-ASCII characters
                            let url_encode = |text: &str| -> String {
                                let mut encoded = String::new();
                                for byte in text.bytes() {
                                    match byte {
                                        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                                            encoded.push(byte as char);
                                        }
                                        b' ' => {
                                            encoded.push('+');
                                        }
                                        _ => {
                                            encoded.push_str(&format!("%{:02X}", byte));
                                        }
                                    }
                                }
                                encoded
                            };

                            // Generate copyright_link from copyright text if not provided by API
                            let copyright_text = bing_image.copyright.clone().unwrap_or_default();
                            let generated_link = if copyright_text.is_empty() {
                                String::new()
                            } else {
                                // URL encode the copyright text for use in search query
                                let encoded_copyright = url_encode(&copyright_text);
                                format!("/search?q={}&form=hpcapt", encoded_copyright)
                            };

                            // Use API-provided copyright_link if available, otherwise use generated link
                            let final_copyright_link = match bing_image.copyright_link.clone() {
                                Some(link) if !link.trim().is_empty() => link,
                                _ => generated_link,
                            };

                            // Fetch status from database using base_url (not full_url with size params)
                            // TODO: Use ViewModel to get status
                            let status = None; // Temporarily disabled - use ViewModel instead

                            let carousel_image = CarouselImage {
                                title: display_title.clone(),
                                copyright: copyright_text,
                                copyright_link: final_copyright_link,
                                base_url: full_url.clone(),  // Use full_url as base for old carousel
                                thumbnail_url: thumbnail_url.clone(),
                                full_url: full_url.clone(),
                                image_bytes: None,
                                status,
                            };
                            
                            self.carousel_images.push(carousel_image.clone());
                            
                            // Check cache before downloading thumbnails
                            if self.image_cache.contains_key(&thumbnail_url) {
                                info!("Using cached thumbnail for: {}", display_title);
                                continue;
                            }
                            
                            // Download thumbnails using the same pattern as core
                            let ctx = ui.ctx().clone();
                            let (sender, promise) = Promise::new();
                            let request = ehttp::Request::get(&thumbnail_url);

                            // Use cache if available
                            let cache = self.ehttp_cache.clone();
                            let fetch_fn = move |response: Result<ehttp::Response, String>| {
                                ctx.request_repaint();
                                let result = response.map(|response| {
                                    info!("Bing image response: status={}, size={} bytes", response.status, response.bytes.len());

                                    if response.status == 200 && !response.bytes.is_empty() {
                                        let image_bytes = response.bytes.to_vec();
                                        info!("Loading carousel image: {} bytes from {}", image_bytes.len(), response.url);
                                        ctx.include_bytes(response.url.clone(), response.bytes.clone());
                                        ctx.request_repaint();
                                        let _image = Image::from_uri(response.url.clone());
                                        info!("Created carousel image widget for: {}", response.url);

                                        CarouselImage {
                                            title: carousel_image.title.clone(),
                                            copyright: carousel_image.copyright.clone(),
                                            copyright_link: carousel_image.copyright_link.clone(),
                                            base_url: carousel_image.base_url.clone(),
                                            thumbnail_url: carousel_image.thumbnail_url.clone(),
                                            full_url: carousel_image.full_url.clone(),
                                            image_bytes: Some(image_bytes),
                                            status: carousel_image.status.clone(),
                                        }
                                    } else {
                                        // Default fallback - mark for removal
                                        info!("Failed to load image from {}: status {} - marking for removal", response.url, response.status);
                                        CarouselImage {
                                            title: "REMOVE_ME".to_string(), // Special marker
                                            base_url: carousel_image.base_url.clone(),
                                            copyright: carousel_image.copyright.clone(),
                                            copyright_link: carousel_image.copyright_link.clone(),
                                            thumbnail_url: carousel_image.thumbnail_url.clone(),
                                            full_url: carousel_image.full_url.clone(),
                                            image_bytes: None,
                                            status: carousel_image.status.clone(),
                                        }
                                    }
                                });
                                sender.send(result);
                            };

                            if let Some(cache) = cache {
                                cache.fetch(request, Some(7 * 24 * 3600), fetch_fn);
                            } else {
                                ehttp::fetch(request, fetch_fn);
                            }

                        self.carousel_promises.push(promise);
                        }
                        
                        // Force another repaint after adding all promises
                        ui.ctx().request_repaint();

                    info!("✅ PROMISE: Finished processing all images");
                    info!("📊 PROMISE: Final carousel state - {} images total", self.carousel_images.len());
                }
                Err(e) => {
                    error!("❌ PROMISE: Failed to fetch Bing API data: {}", e);
                    self.bing_api_promise = None;
                    self.bing_loading_dialog_open = false; // Close loading dialog on error
                    self.bing_loading_progress = None; // Clear progress on error
                    self.loading_more = false; // Reset loading state on error
                    error!("❌ PROMISE: Cleaned up after error, ready for retry");

                    // Check if this is a "no more data" error to prevent infinite retries
                    if e.contains("No more historical data available") {
                        warn!("All historical data exhausted, disabling further infinite scroll attempts");
                        self.all_data_exhausted = true;
                    }
                    
                    // Show error message to user (but reduce frequency for "no more data" errors)
                    if !self.all_data_exhausted {
                        self.wallpaper_status = Some(format!("✗ {}", e));
                        self.wallpaper_start_time = Some(SystemTime::now());
                    }
                    
                    // Force repaint to update UI on error
                    ui.ctx().request_repaint();
                }
            }
        }

        // Poll carousel thumbnail promises and update carousel_images with downloaded bytes
        let mut completed_promises = Vec::new();
        for (idx, promise) in self.carousel_promises.iter().enumerate() {
            if let Some(result) = promise.ready() {
                completed_promises.push(idx);
                match result {
                    Ok(carousel_image) => {
                        // Find and update the carousel image with matching thumbnail_url
                        if let Some(existing_image) = self.carousel_images.iter_mut()
                            .find(|img| img.thumbnail_url == carousel_image.thumbnail_url) {
                            // Update with downloaded bytes
                            existing_image.image_bytes = carousel_image.image_bytes.clone();
                            trace!("Updated carousel image bytes for: {}", carousel_image.title);
                        }
                        // Also update cache
                        self.image_cache.insert(carousel_image.thumbnail_url.clone(), carousel_image.clone());
                    }
                    Err(e) => {
                        error!("Failed to load carousel thumbnail: {}", e);
                    }
                }
            }
        }

        // Remove completed promises in reverse order to maintain indices
        for idx in completed_promises.iter().rev() {
            let _ = self.carousel_promises.remove(*idx);
        }

        // Request repaint if we updated any images
        if !completed_promises.is_empty() {
            ui.ctx().request_repaint();
        }

        // Display main panel image (high resolution from selected carousel image)
        // Only show old main panel if not using new carousel (to avoid duplicate)
        if !use_new_carousel {
            let has_main_image = self.main_panel_image.is_some();

            if has_main_image {
            // Clone the necessary data to avoid borrowing conflicts
            let main_image = self.main_panel_image.as_ref().unwrap().clone();

            ui.separator();

            // Add favorite and blacklist toggle switches
            // Use responsive layout: horizontal for wide screens, vertical for narrow
            let total_available_width = ui.available_width();
            let use_horizontal = total_available_width >= 900.0;

            // Get current status (needed for both layouts)
            let mut is_favorite = self.main_panel_image.as_ref()
                .and_then(|img| img.status.as_ref().map(|s| s == "keepfavorite"))
                .unwrap_or(false);
            let mut is_blacklisted = self.main_panel_image.as_ref()
                .and_then(|img| img.status.as_ref().map(|s| s == "blacklisted"))
                .unwrap_or(false);

            // Extract base URL (remove size parameters) for database operations
            let _base_url = main_image.full_url
                .split("&w=").next()
                .unwrap_or(&main_image.full_url)
                .to_string();

            if use_horizontal {
                // Wide screen: horizontal layout with title on left, toggles on right
                ui.horizontal(|ui| {
                    let button_area_width = 250.0;
                    let title_max_width = (total_available_width - button_area_width).max(100.0);

                    // Title with dynamic width and text wrapping
                    ui.allocate_ui_with_layout(
                        egui::vec2(title_max_width, ui.available_height()),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.label(tr!("image-title-label", { title: &main_image.title }));
                        }
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {

                    // Blacklist switch
                    let blacklist_switch = switch(&mut is_blacklisted)
                        .with_icons(ICON_BLOCK, ICON_BLOCK)
                        .show_track_outline(true);
                    if ui.add(blacklist_switch).changed() {
                        // TODO: Implement blacklist switch using ViewModel
                        warn!("Blacklist switch disabled - tray_logic removed");
                    }
                    ui.label(tr!("switch-blacklist"));

                    ui.add_space(10.0);

                    // Favorite switch
                    let favorite_switch = switch(&mut is_favorite)
                        .with_icons(ICON_STAR, ICON_STAR_OUTLINE)
                        .show_track_outline(true);
                    if ui.add(favorite_switch).changed() {
                        // TODO: Implement favorite switch using ViewModel
                        warn!("Favorite switch disabled - tray_logic removed");
                    }
                    ui.label(tr!("switch-favorite"));
                });
            });
            } else {
                // Narrow screen: vertical layout with title on top, toggles below
                ui.vertical(|ui| {
                    // Title (full width, wrapping enabled)
                    ui.label(tr!("image-title-label", { title: &main_image.title }));

                    ui.add_space(5.0);

                    // Toggles row
                    ui.horizontal(|ui| {
                        // Favorite switch
                        let favorite_switch = switch(&mut is_favorite)
                            .with_icons(ICON_STAR, ICON_STAR_OUTLINE)
                            .show_track_outline(true);
                        if ui.add(favorite_switch).changed() {
                            // TODO: Implement favorite switch using ViewModel
                            warn!("Favorite switch disabled - tray_logic removed");
                        }
                        ui.label(tr!("switch-favorite"));

                        ui.add_space(10.0);

                        // Blacklist switch
                        let blacklist_switch = switch(&mut is_blacklisted)
                            .with_icons(ICON_BLOCK, ICON_BLOCK)
                            .show_track_outline(true);
                        if ui.add(blacklist_switch).changed() {
                            // TODO: Implement blacklist switch using ViewModel
                            warn!("Blacklist switch disabled - tray_logic removed");
                        }
                        ui.label(tr!("switch-blacklist"));
                    });
                });
            }

            // show copyright if available
            if !main_image.copyright.is_empty() {
                ui.label(tr!("image-copyright-label", { copyright: &main_image.copyright }));
            }

            // Add wallpaper button for images
            ui.horizontal(|ui| {

                if ui.button(tr!("button-set-wallpaper")).clicked() {
                    if let Some(bytes) = &main_image.image_bytes {
                        if !bytes.is_empty() {
                            let image_data = bytes.clone();
                            let setter = self.wallpaper_setter.clone();
                            info!("Starting wallpaper setting with {} bytes", image_data.len());
                            // Start wallpaper setting in background thread using bytes directly
                            std::thread::spawn(move || {
                                log::info!("BingtrayApp: Starting wallpaper setting from bytes in background thread");
                                let result = if let Some(setter) = setter {
                                    setter.set_wallpaper_from_bytes(&image_data)
                                } else {
                                    Err(std::io::Error::new(std::io::ErrorKind::NotFound, "No wallpaper setter available"))
                                };
                                match result {
                                    Ok(true) => {
                                        log::info!("BingtrayApp: Wallpaper setting from bytes completed successfully");
                                    }
                                    Ok(false) => {
                                        log::error!("BingtrayApp: Wallpaper setting from bytes failed");
                                    }
                                    Err(e) => {
                                        log::error!("BingtrayApp: Error during wallpaper setting from bytes: {}", e);
                                    }
                                }
                            });
                            // Immediately update UI status without waiting
                            self.wallpaper_status = Some("✓ Wallpaper setting started (using bytes)".to_string());
                            self.wallpaper_start_time = Some(SystemTime::now());
                            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
                            log::info!("BingtrayApp: Finished processing wallpaper setting request from bytes");
                        } else {
                            error!("No image data available");
                            self.wallpaper_status = Some("✗ No image data available".to_string());
                            self.wallpaper_start_time = Some(SystemTime::now());
                        }
                    } else {
                        error!("No image data available");
                        self.wallpaper_status = Some("✗ No image data available".to_string());
                        self.wallpaper_start_time = Some(SystemTime::now());
                    }
                }

                // Add cropped wallpaper button
                if ui.button(tr!("button-set-cropped-wallpaper")).clicked() {
                    if let Some(bytes) = &main_image.image_bytes {
                        if !bytes.is_empty() {
                            let image_data = bytes.clone();
                            let setter = self.wallpaper_setter.clone();
                            
                            // Calculate crop rectangle using screen aspect ratio approach (like the Kotlin example)
                            info!("Square corners: {:?}", self.square_corners);
                            info!("Square center: {:?}, size factor: {}, screen ratio: {}", self.square_center, self.square_size_factor, self.screen_ratio);
                            
                            let crop_rect = {
                                // Get actual image dimensions from the image bytes
                                let (bitmap_width, bitmap_height) = if let Some(bytes) = &main_image.image_bytes {
                                    // Decode image to get actual dimensions using the correct API
                                    match image::ImageReader::new(std::io::Cursor::new(bytes))
                                        .with_guessed_format()
                                    {
                                        Ok(reader) => {
                                            match reader.decode() {
                                                Ok(img) => {
                                                    let (w, h) = (img.width() as i32, img.height() as i32);
                                                    info!("Decoded actual image dimensions: {}x{}", w, h);
                                                    (w, h)
                                                }
                                                Err(e) => {
                                                    warn!("Failed to decode image for dimensions: {}, using fallback", e);
                                                    (1920, 1080)
                                                }
                                            }
                                        }
                                        Err(e) => {
                                            warn!("Failed to create image reader for dimensions: {}, using fallback", e);
                                            (1920, 1080)
                                        }
                                    }
                                } else {
                                    // Fallback to typical Bing wallpaper dimensions
                                    (1920, 1080)
                                };
                                
                                info!("Using bitmap {}x{} for selected rectangle cropping", bitmap_width, bitmap_height);
                                info!("Selected rectangle corners: top-left=({:.1},{:.1}), bottom-right=({:.1},{:.1})", 
                                      self.square_corners[0].x, self.square_corners[0].y,
                                      self.square_corners[2].x, self.square_corners[2].y);
                                
                                // Use selected rectangle coordinates, but extend right edge to image right end
                                // square_corners[0] = top-left, square_corners[2] = bottom-right
                                // Convert from image display coordinates to actual bitmap pixel coordinates
                                // The square_corners are in the coordinate system of the displayed image
                                // We need to scale them to match the actual bitmap dimensions
                                
                                let (left, top, bottom, right) = if let Some(display_rect) = self.image_display_rect {
                                    // Transform coordinates from display space to bitmap space
                                    let display_width = display_rect.width();
                                    let display_height = display_rect.height();
                                    
                                    // Calculate the actual image dimensions as displayed (considering aspect ratio)
                                    let image_aspect_ratio = bitmap_width as f32 / bitmap_height as f32;
                                    let display_aspect_ratio = display_width / display_height;
                                    
                                    // Determine actual image display area within the display_rect
                                    let (actual_img_width, actual_img_height, img_offset_x, img_offset_y) = if image_aspect_ratio > display_aspect_ratio {
                                        // Image is wider than display area - letterboxed top/bottom
                                        let actual_width = display_width;
                                        let actual_height = display_width / image_aspect_ratio;
                                        let offset_y = (display_height - actual_height) / 2.0;
                                        (actual_width, actual_height, 0.0, offset_y)
                                    } else {
                                        // Image is taller than display area - letterboxed left/right
                                        let actual_height = display_height;
                                        let actual_width = display_height * image_aspect_ratio;
                                        let offset_x = (display_width - actual_width) / 2.0;
                                        (actual_width, actual_height, offset_x, 0.0)
                                    };
                                    
                                    // Convert square corners from screen coordinates to image display coordinates
                                    // NOTE: The square corners are already relative to the displayed image, not screen
                                    let img_relative_top_left_x = self.square_corners[0].x;
                                    let img_relative_top_left_y = self.square_corners[0].y;
                                    let img_relative_bottom_right_x = self.square_corners[2].x;
                                    let img_relative_bottom_right_y = self.square_corners[2].y;
                                    
                                    // Clamp coordinates to image display area
                                    let clamped_top_left_x = img_relative_top_left_x.max(0.0).min(actual_img_width);
                                    let clamped_top_left_y = img_relative_top_left_y.max(0.0).min(actual_img_height);
                                    let clamped_bottom_right_x = img_relative_bottom_right_x.max(0.0).min(actual_img_width);
                                    let clamped_bottom_right_y = img_relative_bottom_right_y.max(0.0).min(actual_img_height);
                                    
                                    // Convert to relative coordinates within the actual image area (0.0 to 1.0)
                                    let rel_left = if actual_img_width > 0.0 { clamped_top_left_x / actual_img_width } else { 0.0 };
                                    let rel_top = if actual_img_height > 0.0 { clamped_top_left_y / actual_img_height } else { 0.0 };
                                    let rel_right = if actual_img_width > 0.0 { clamped_bottom_right_x / actual_img_width } else { 1.0 };
                                    let rel_bottom = if actual_img_height > 0.0 { clamped_bottom_right_y / actual_img_height } else { 1.0 };
                                    
                                    // Convert relative coordinates to bitmap pixel coordinates
                                    let left = ((rel_left * bitmap_width as f32).max(0.0)).min(bitmap_width as f32 - 1.0) as i32;
                                    let top = ((rel_top * bitmap_height as f32).max(0.0)).min(bitmap_height as f32 - 1.0) as i32;
                                    let right = ((rel_right * bitmap_width as f32).max(0.0)).min(bitmap_width as f32) as i32;
                                    let bottom = ((rel_bottom * bitmap_height as f32).max(0.0)).min(bitmap_height as f32) as i32;
                                    
                                    // Ensure bottom is greater than top to avoid zero-height rectangles
                                    let bottom = if bottom <= top {
                                        warn!("Rectangle has zero or negative height! top={}, bottom={}, forcing minimum height", top, bottom);
                                        (top + bitmap_height / 4).min(bitmap_height) // Use 1/4 of image height as minimum
                                    } else {
                                        bottom
                                    };
                                    
                                    info!("Display rect: {}x{} at ({:.1},{:.1})", display_width, display_height, display_rect.min.x, display_rect.min.y);
                                    info!("Image aspect: {:.3}, display aspect: {:.3}", image_aspect_ratio, display_aspect_ratio);
                                    info!("Actual image area: {}x{} at offset ({:.1},{:.1})", actual_img_width, actual_img_height, img_offset_x, img_offset_y);
                                    info!("Original square corners: top-left=({:.1},{:.1}), bottom-right=({:.1},{:.1})", 
                                          self.square_corners[0].x, self.square_corners[0].y, 
                                          self.square_corners[2].x, self.square_corners[2].y);
                                    info!("Clamped square corners: top-left=({:.1},{:.1}), bottom-right=({:.1},{:.1})", 
                                          clamped_top_left_x, clamped_top_left_y, 
                                          clamped_bottom_right_x, clamped_bottom_right_y);
                                    info!("Relative coords: left={:.3}, top={:.3}, right={:.3}, bottom={:.3}", rel_left, rel_top, rel_right, rel_bottom);
                                    info!("Bitmap dimensions: {}x{}, transformed coords: left={}, top={}, right={}, bottom={}", bitmap_width, bitmap_height, left, top, right, bottom);
                                    
                                    (left, top, bottom, right)
                                } else {
                                    // Fallback if display rect is not available (shouldn't happen)
                                    warn!("Image display rect not available, using direct coordinate mapping");
                                    // Assume square corners are already in image coordinate space
                                    let left = (self.square_corners[0].x.max(0.0)).min(bitmap_width as f32 - 1.0) as i32;
                                    let top = (self.square_corners[0].y.max(0.0)).min(bitmap_height as f32 - 1.0) as i32;
                                    let right = (self.square_corners[2].x.max(0.0)).min(bitmap_width as f32) as i32;
                                    let bottom = (self.square_corners[2].y.max(0.0)).min(bitmap_height as f32) as i32;
                                    (left, top, bottom, right)
                                };
                                
                                // Ensure coordinates are within image bounds
                                let left = left.max(0).min(bitmap_width - 1);
                                let top = top.max(0).min(bitmap_height - 1);
                                let right = right.max(left + 1).min(bitmap_width);
                                let bottom = bottom.max(top + 1).min(bitmap_height);
                                
                                let crop = (left, top, right, bottom);
                                info!("Final crop coordinates: left={}, top={}, right={}, bottom={} ({}x{} pixels)", 
                                      crop.0, crop.1, crop.2, crop.3, crop.2 - crop.0, crop.3 - crop.1);
                                info!("Selection represents {:.1}% width and {:.1}% height of original image",
                                      ((crop.2 - crop.0) as f32 / bitmap_width as f32) * 100.0,
                                      ((crop.3 - crop.1) as f32 / bitmap_height as f32) * 100.0);
                                Some(crop)
                            };
                            
                            if let Some(crop) = crop_rect {
                                info!("Starting cropped wallpaper setting with {} bytes, crop: left={}, top={}, right={}, bottom={}", image_data.len(), crop.0, crop.1, crop.2, crop.3);
                            } else {
                                info!("Starting cropped wallpaper setting with {} bytes, crop: None", image_data.len());
                            }
                            
                            // Use Rust image cropping to pre-crop the bytes before sending to Android
                            let final_image_data = if let Some((left, top, right, bottom)) = crop_rect {
                                info!("Attempting to crop image in Rust before sending to Android");
                                match image::ImageReader::new(std::io::Cursor::new(&image_data))
                                    .with_guessed_format()
                                {
                                    Ok(reader) => {
                                        match reader.decode() {
                                            Ok(mut img) => {
                                                info!("Successfully decoded image for cropping: {}x{}", img.width(), img.height());
                                                // Ensure crop coordinates are within image bounds
                                                let img_width = img.width() as i32;
                                                let img_height = img.height() as i32;
                                                let crop_left = left.max(0).min(img_width);
                                                let crop_top = top.max(0).min(img_height);
                                                let crop_right = right.max(crop_left).min(img_width);
                                                let crop_bottom = bottom.max(crop_top).min(img_height);
                                                
                                                info!("Cropping image from {}x{} with rect ({}, {}, {}, {})", 
                                                      img_width, img_height, crop_left, crop_top, crop_right, crop_bottom);
                                                
                                                // Crop the image
                                                let cropped_img = img.crop(
                                                    crop_left as u32, 
                                                    crop_top as u32, 
                                                    (crop_right - crop_left) as u32, 
                                                    (crop_bottom - crop_top) as u32
                                                );
                                                
                                                info!("Cropped image to {}x{}", cropped_img.width(), cropped_img.height());
                                                
                                                // Encode back to JPEG
                                                let mut output = Vec::new();
                                                match cropped_img.write_to(&mut std::io::Cursor::new(&mut output), image::ImageFormat::Jpeg) {
                                                    Ok(_) => {
                                                        info!("Successfully re-encoded cropped image: {} bytes", output.len());
                                                        output
                                                    }
                                                    Err(e) => {
                                                        warn!("Failed to re-encode cropped image: {}, using original", e);
                                                        image_data
                                                    }
                                                }
                                            }
                                            Err(e) => {
                                                warn!("Failed to decode image for cropping: {}, using original", e);
                                                image_data
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        warn!("Failed to create reader for cropping: {}, using original", e);
                                        image_data
                                    }
                                }
                            } else {
                                info!("No crop rectangle provided, using original image");
                                image_data
                            };
                            
                            // Start wallpaper setting in background thread using pre-cropped bytes
                            std::thread::spawn(move || {
                                log::info!("BingtrayApp: Starting wallpaper setting with pre-cropped image bytes");
                                let result = if let Some(setter) = setter {
                                    setter.set_wallpaper_from_bytes(&final_image_data)
                                } else {
                                    Err(std::io::Error::new(std::io::ErrorKind::NotFound, "No wallpaper setter available"))
                                };
                                match result {
                                    Ok(true) => {
                                        log::info!("BingtrayApp: Cropped wallpaper setting completed successfully");
                                    }
                                    Ok(false) => {
                                        log::error!("BingtrayApp: Cropped wallpaper setting failed");
                                    }
                                    Err(e) => {
                                        log::error!("BingtrayApp: Error during cropped wallpaper setting: {}", e);
                                    }
                                }
                            });
                            
                            // Immediately update UI status without waiting
                            self.wallpaper_status = Some("✓ Cropped wallpaper setting started".to_string());
                            self.wallpaper_start_time = Some(SystemTime::now());
                            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
                            log::info!("BingtrayApp: Finished processing cropped wallpaper setting request from bytes");
                        } else {
                            error!("No image data available for cropped wallpaper");
                            self.wallpaper_status = Some("✗ No image data available for cropped wallpaper".to_string());
                            self.wallpaper_start_time = Some(SystemTime::now());
                        }
                    } else {
                        error!("No image data available for cropped wallpaper");
                        self.wallpaper_status = Some("✗ No image data available for cropped wallpaper".to_string());
                        self.wallpaper_start_time = Some(SystemTime::now());
                    }
                }

                // Show copyright button and open copyright_link on click
                if !main_image.copyright.is_empty() && !main_image.copyright_link.is_empty() {
                    if ui.button(tr!("button-more-info")).clicked() {
                        match Self::resolve_url(&main_image.copyright_link) {
                            Some(copyright_url) => {
                                info!("Opening copyright URL: {}", copyright_url);
                                if let Err(e) = webbrowser::open(&copyright_url) {
                                    error!("Failed to open copyright URL: {}", e);
                                    self.wallpaper_status = Some(format!("✗ Failed to open copyright URL: {}", e));
                                    self.wallpaper_start_time = Some(SystemTime::now());
                                } else {
                                    self.wallpaper_status = Some("✓ Opened copyright URL".to_string());
                                    self.wallpaper_start_time = Some(SystemTime::now());
                                }
                            }
                            None => {
                                error!("Invalid copyright URL, cannot open: {}", main_image.copyright_link);
                                self.wallpaper_status = Some("✗ Invalid copyright URL".to_string());
                                self.wallpaper_start_time = Some(SystemTime::now());
                            }
                        }
                    }
                }
            });

            // Update screen ratio before rendering
            self.update_screen_ratio(ui);

            // Display the main panel image with square shape overlay
            if let Some(image_bytes) = &main_image.image_bytes {
                // Only log when the main panel image changes
                let image_url = &main_image.full_url;
                if self.current_main_image_url.as_ref() != Some(image_url) {
                    info!("Displaying main panel image with square overlay: {}", main_image.title);
                    self.current_main_image_url = Some(image_url.clone());
                }

                // Display the background image first
                // Force consistent 16:9 aspect ratio
                let available_width = ui.available_width();
                let target_height = available_width * 9.0 / 16.0; // Force 16:9 aspect ratio
                let image_widget = egui::Image::from_bytes(format!("bytes://main_panel_image_{}", main_image.full_url), image_bytes.clone())
                    .fit_to_exact_size(egui::Vec2::new(available_width, target_height));
                let image_response = ui.add(image_widget);

                // Now overlay the square shape on top
                let overlay_rect = image_response.rect;

                // Store the image display rect for coordinate transformation
                self.image_display_rect = Some(overlay_rect);

                // Reset rectangle size for new image if needed
                if self.reset_rectangle_for_new_image {
                    let (actual_screen_width, actual_screen_height) = self.get_actual_screen_size();
                    let actual_screen_size = Vec2::new(actual_screen_width, actual_screen_height);
                    self.initialize_rectangle_for_image(overlay_rect, actual_screen_size);
                    self.reset_rectangle_for_new_image = false;
                } else {
                    // Always update the screen ratio when image display changes
                    let (actual_screen_width, actual_screen_height) = self.get_actual_screen_size();
                    let actual_screen_ratio = actual_screen_width / actual_screen_height;
                    if (actual_screen_ratio - self.screen_ratio).abs() > 0.01 {
                        self.screen_ratio = actual_screen_ratio;
                        self.update_square_corners();
                    }
                }

                ui.scope_builder(
                    egui::UiBuilder::new().max_rect(overlay_rect),
                    |ui| {
                        self.render_square_shape(ui, overlay_rect);
                    }
                );

            } else {
                // Main panel image bytes is None
            }
            } else if let Some(_selected_image) = &self.selected_carousel_image {
                ui.separator();
                ui.label(tr!("status-loading-high-res"));
                ui.spinner();
            }
        } // end if !use_new_carousel

        // Display user mismatch warning (persistent)
        if let Some(warning) = &self.user_mismatch_warning {
            ui.separator();
            ui.horizontal(|ui| {
                ui.colored_label(egui::Color32::from_rgb(255, 165, 0), "⚠ "); // Orange warning
                ui.colored_label(egui::Color32::from_rgb(255, 165, 0), warning);
            });
        }

        // Handle wallpaper status display
        if let Some(status) = &self.wallpaper_status {
            if let Some(start_time) = self.wallpaper_start_time {
                let elapsed = SystemTime::now().duration_since(start_time).unwrap_or_default();

                if elapsed.as_secs() < 10 {
                    // Show status for up to 10 seconds
                    ui.horizontal(|ui| {
                        if status.contains("started") {
                            ui.spinner();
                            ui.colored_label(egui::Color32::BLUE, status);
                        } else if status.contains("success") {
                            ui.colored_label(egui::Color32::GREEN, status);
                        } else {
                            ui.colored_label(ui.visuals().error_fg_color, status);
                        }
                    });
                    // Keep requesting repaints
                    ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
                } else {
                    // Clear status after 10 seconds
                    self.wallpaper_status = None;
                    self.wallpaper_start_time = None;
                }
            }
        }
    }

    fn get_theme(&self) -> MaterialThemeContext {
        if let Ok(theme) = get_global_theme().lock() {
            theme.clone()
        } else {
            MaterialThemeContext::default()
        }
    }

    fn update_theme<F>(&self, update_fn: F)
    where
        F: FnOnce(&mut MaterialThemeContext),
    {
        if let Ok(mut theme) = get_global_theme().lock() {
            update_fn(&mut *theme);
        }
    }

    fn load_theme_from_file(
        &self,
        file_path: &PathBuf,
    ) -> Result<MaterialThemeFile, Box<dyn std::error::Error>> {
        let content = std::fs::read_to_string(file_path)?;
        let theme: MaterialThemeFile = serde_json::from_str(&content)?;
        Ok(theme)
    }

    fn load_theme_file(&mut self) {
        // Open the file dialog to pick a file.
        // self.file_dialog.pick_file();
    }

    fn apply_theme(&self, ctx: &egui::Context) {
        let theme = self.get_theme();

        let mut visuals = match theme.theme_mode {
            ThemeMode::Light => egui::Visuals::light(),
            ThemeMode::Dark => egui::Visuals::dark(),
            ThemeMode::Auto => {
                // Use system preference or default to light
                if ctx.style().visuals.dark_mode {
                    egui::Visuals::dark()
                } else {
                    egui::Visuals::light()
                }
            }
        };

        // Apply Material Design 3 colors if theme is loaded
        let primary_color = theme.get_primary_color();
        let on_primary = theme.get_on_primary_color();
        let surface = theme.get_surface_color(visuals.dark_mode);
        let _on_surface = theme.get_color_by_name("onSurface");
        let _background = theme.get_color_by_name("background");
        let _on_background = theme.get_color_by_name("onBackground");

        // Apply colors to visuals
        visuals.selection.bg_fill = primary_color;
        visuals.selection.stroke.color = primary_color;
        visuals.hyperlink_color = primary_color;

        // Button and widget colors
        visuals.widgets.noninteractive.bg_fill = surface;

        visuals.widgets.inactive.bg_fill = Color32::from_rgba_unmultiplied(
            primary_color.r(),
            primary_color.g(),
            primary_color.b(),
            20,
        );

        visuals.widgets.hovered.bg_fill = Color32::from_rgba_unmultiplied(
            primary_color.r(),
            primary_color.g(),
            primary_color.b(),
            40,
        );

        visuals.widgets.active.bg_fill = primary_color;
        visuals.widgets.active.fg_stroke.color = on_primary;

        // Window background
        visuals.window_fill = surface;
        visuals.panel_fill = theme.get_color_by_name("surfaceContainer");

        // Text colors
        // visuals.override_text_color = Some(background);

        // Apply surface colors
        visuals.extreme_bg_color = theme.get_color_by_name("surfaceContainerLowest");

        ctx.set_visuals(visuals);
    }

    // Helper to get database connection
    #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
    fn get_db_connection(&self) -> anyhow::Result<diesel::SqliteConnection> {
        use diesel::Connection;
        let db_path = crate::db::get_database_path()?;
        let mut conn = diesel::SqliteConnection::establish(&db_path.to_string_lossy())?;

        // Run migrations
        use diesel_migrations::MigrationHarness;
        conn.run_pending_migrations(crate::db::MIGRATIONS)
            .map_err(|e| anyhow::anyhow!("Migration failed: {}", e))?;

        Ok(conn)
    }

    // Menu action: Open cache directory
    #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
    fn open_cache_directory(&self) -> anyhow::Result<()> {
        let config = Config::new()?;
        let path = &config.cached_dir;

        #[cfg(target_os = "linux")]
        {
            std::process::Command::new("xdg-open")
                .arg(path)
                .spawn()?;
        }

        #[cfg(target_os = "macos")]
        {
            std::process::Command::new("open")
                .arg(path)
                .spawn()?;
        }

        #[cfg(target_os = "windows")]
        {
            std::process::Command::new("explorer")
                .arg(path)
                .spawn()?;
        }

        info!("Opened cache directory: {:?}", path);
        Ok(())
    }

    // Menu action: Set next market wallpaper
    #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
    fn set_next_market_wallpaper(&mut self) -> anyhow::Result<()> {
        use crate::viewmodel::commands::download_and_set_next_wallpaper_sync;

        let mut conn = self.get_db_connection()?;
        let result = download_and_set_next_wallpaper_sync(&mut conn)?;
        info!("Set next wallpaper: {}", result.title);

        // Reload carousel to show newly downloaded images
        if let Some(ref viewmodel) = self.viewmodel {
            self.carousel_pages.clear();
            self.carousel_loading = true;
            viewmodel.send_command(crate::viewmodel::ViewModelCommand::LoadCarouselPage {
                filter: self.carousel_filter.to_image_status(),
                page: 0,
            }).ok();
        }

        Ok(())
    }

    // Menu action: Keep current wallpaper
    #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
    fn keep_current_wallpaper(&mut self) -> anyhow::Result<()> {
        use crate::viewmodel::commands::keep_current_wallpaper_sync;

        let mut conn = self.get_db_connection()?;
        if let Some(title) = keep_current_wallpaper_sync(&mut conn)? {
            info!("Kept current wallpaper: {}", title);
            Ok(())
        } else {
            anyhow::bail!("No current wallpaper to keep")
        }
    }

    // Menu action: Blacklist current wallpaper
    #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
    fn blacklist_current_wallpaper(&mut self) -> anyhow::Result<()> {
        use crate::viewmodel::commands::blacklist_current_wallpaper_sync;

        let mut conn = self.get_db_connection()?;
        if let Some(title) = blacklist_current_wallpaper_sync(&mut conn)? {
            info!("Blacklisted current wallpaper: {}", title);
            Ok(())
        } else {
            anyhow::bail!("No current wallpaper to blacklist")
        }
    }

    // Menu action: Set random favorite wallpaper
    #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
    fn set_random_favorite_wallpaper(&mut self) -> anyhow::Result<()> {
        use crate::viewmodel::commands::set_random_favorite_wallpaper_sync;

        let mut conn = self.get_db_connection()?;
        if let Some(title) = set_random_favorite_wallpaper_sync(&mut conn)? {
            info!("Set random favorite: {}", title);
            Ok(())
        } else {
            anyhow::bail!("No favorite wallpapers available")
        }
    }

    // Helper: Get menu state (for navigation menu)
    // Returns: (has_next_available, can_keep, can_blacklist, has_kept_wallpapers, current_title, wallpaper_status)
    #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
    fn get_menu_state(&self) -> anyhow::Result<(bool, bool, bool, bool, String, String)> {
        use crate::db::operations;
        use crate::viewmodel::commands::get_current_desktop_wallpaper_url_sync;

        let mut conn = self.get_db_connection()?;

        // Get unprocessed count for status
        let unprocessed_count = operations::count_by_status(&mut conn, crate::db::ImageStatus::Unprocessed)?;
        let wallpaper_status = format!("({} available)", unprocessed_count);

        // Get current wallpaper info
        let (can_keep, can_blacklist, current_title) = if let Ok(Some(url)) = get_current_desktop_wallpaper_url_sync(&mut conn) {
            if let Ok(Some(image)) = operations::get_image(&mut conn, &url) {
                // Don't truncate here - let wrap_text() handle it properly
                let title = image.title.clone();

                let can_keep = image.status != crate::db::ImageStatus::KeepFavorite.as_str();
                let can_blacklist = true;

                (can_keep, can_blacklist, title)
            } else {
                (false, false, String::new())
            }
        } else {
            (false, false, String::new())
        };

        // Check if there are kept wallpapers
        let has_kept_wallpapers = operations::count_by_status(&mut conn, crate::db::ImageStatus::KeepFavorite)? > 0;

        // has_next_available is always true (auto-download when needed)
        Ok((true, can_keep, can_blacklist, has_kept_wallpapers, current_title, wallpaper_status))
    }

    /// Change carousel filter and restore scroll position
    fn change_filter(&mut self, new_filter: CarouselFilter) {
        if new_filter == self.carousel_filter {
            return;  // No change
        }

        log::info!("Changing filter from {:?} to {:?}", self.carousel_filter, new_filter);

        // Save current scroll position for old filter
        self.carousel_scroll_positions.insert(
            self.carousel_filter,
            self.carousel_scroll_offset
        );

        // Change filter
        self.carousel_filter = new_filter;

        // Restore scroll position for new filter (or default to 0)
        self.carousel_scroll_offset = self.carousel_scroll_positions
            .get(&new_filter)
            .copied()
            .unwrap_or(0.0);

        // Clear main image panel when filter changes
        self.main_panel_image = None;
        self.main_image_bytes = None;
        self.selected_image_url = None;
        self.main_image_loading = false;

        // Reset progressive carousel state for new filter
        self.carousel_loaded_images.clear();
        self.carousel_next_batch_index = 0;
        self.carousel_last_scroll_center = 0;

        // Check if we have images for this filter
        if !self.carousel_all_images.contains_key(&new_filter) {
            // Load first page for this filter
            self.load_carousel_page(0);
        }
    }

    /// Load a carousel page via ViewModel
    fn load_carousel_page(&mut self, page: usize) {
        if let Some(ref viewmodel) = self.viewmodel {
            log::info!("Loading carousel page {} with filter {:?}", page, self.carousel_filter);

            self.carousel_loading = true;
            self.carousel_current_page = page;

            let filter_status = self.carousel_filter.to_image_status();
            viewmodel.send_command(crate::viewmodel::ViewModelCommand::LoadCarouselPage {
                filter: filter_status,
                page,
            }).ok();
        }
    }
}

/// Open a directory in the file manager (Desktop only)
#[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
fn open_directory(path: &std::path::Path) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map_err(|e| e.to_string())?;
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(path)
            .spawn()
            .map_err(|e| e.to_string())?;
    }

    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(path)
            .spawn()
            .map_err(|e| e.to_string())?;
    }

    Ok(())
}

fn ui_mainpanel(
    ui: &mut egui::Ui,
    menu_anchor_rect: &mut Option<Rect>,
    _carousel_filter: &mut Option<usize>,
    _carousel_scroll_offset: &mut f32,
    _page_input: &mut String,
    _carousel_images: &[CarouselImage],
) -> bool {
    let trigger_fetch = false;

    // TOP APP BAR
    let interactive_bar = top_app_bar(tr!("app-title"))
        .id_salt("interactive_topappbar")
        .navigation_icon_char(ICON_MENU, || {
            MENU_TOGGLE.store(true, Ordering::Relaxed);
        })
        // .action_icon_char(ICON_SEARCH, || {
        //     SEARCH_TOGGLE.store(true, Ordering::Relaxed);
        // })
        // .action_icon_char(ICON_NOTIFICATIONS, || println!("Interactive: Notifications"))
        // .action_icon_char(ICON_ACCOUNT_CIRCLE, || println!("Interactive: Account"))
        .action_icon_char(ICON_INFO, || {
            ABOUT_TOGGLE.store(true, Ordering::Relaxed);
        })
        .action_icon_char(ICON_SETTINGS, || {
            SETTINGS_TOGGLE.store(true, Ordering::Relaxed);
        })
        .scrolled(false);

    let response = ui.add(interactive_bar);

    // Capture the appbar rect for positioning the navigation menu
    *menu_anchor_rect = Some(Rect::from_min_size(
        response.rect.left_top(),
        egui::vec2(56.0, 64.0),
    ));

    trigger_fetch
}

impl BingtrayApp {
    /// Load initial 8 images for carousel
    fn load_initial_carousel(&mut self) {
        let all_images = self.carousel_all_images.get(&self.carousel_filter).cloned().unwrap_or_default();

        self.carousel_loaded_images = all_images
            .iter()
            .take(8)
            .cloned()
            .collect();

        self.carousel_next_batch_index = 8.min(all_images.len());
        self.carousel_last_scroll_center = 0;

        log::info!("📦 Initial carousel load: {} images (batch size: 8)", self.carousel_loaded_images.len());
    }

    /// Load next 8 images and append to carousel
    fn load_next_carousel_batch(&mut self) {
        let all_images = self.carousel_all_images.get(&self.carousel_filter).cloned().unwrap_or_default();

        let batch: Vec<CarouselImage> = all_images
            .iter()
            .skip(self.carousel_next_batch_index)
            .take(8)
            .cloned()
            .collect();

        let loaded_count = batch.len();
        self.carousel_loaded_images.extend(batch);
        self.carousel_next_batch_index += loaded_count;

        log::info!("📦 Loaded carousel batch: {} images (total: {})", loaded_count, self.carousel_loaded_images.len());
    }

    /// Check if we should load more images based on scroll position
    /// Returns true if scroll center has passed threshold (5, 13, 21, 29, ...)
    fn should_load_more_carousel(&self, scroll_center_index: usize) -> bool {
        let all_images = self.carousel_all_images.get(&self.carousel_filter).cloned().unwrap_or_default();

        // Don't load if we've already loaded all images
        if self.carousel_next_batch_index >= all_images.len() {
            return false;
        }

        // Thresholds: 5, 13, 21, 29, ...
        if scroll_center_index < 5 {
            return false;
        }

        // Check if we're at a threshold
        let offset_from_first_threshold = scroll_center_index.saturating_sub(5);
        let is_at_threshold = offset_from_first_threshold % 8 == 0;

        if !is_at_threshold {
            return false;
        }

        // Calculate how many items we should have loaded by this threshold
        let batches_needed = 1 + (offset_from_first_threshold / 8);
        let items_needed = 8 + (batches_needed * 8);

        // Load more if we don't have enough items yet
        self.carousel_loaded_images.len() < items_needed
    }

    /// Get scroll center index from carousel scroll offset
    fn get_carousel_scroll_center_index(&self) -> usize {
        let item_extent = 200.0; // Same as carousel item_extent
        // Carousel typically shows ~4 items, so center is ~2 items from left edge
        let visible_items_half = 2.0;
        ((self.carousel_scroll_offset / item_extent) + visible_items_half).floor() as usize
    }

    pub fn set_wallpaper_setter(&mut self, setter: Arc<dyn WallpaperSetter + Send + Sync>) {
        self.wallpaper_setter = Some(setter);
    }

    pub fn set_screen_size_provider(&mut self, provider: Arc<dyn ScreenSizeProvider + Send + Sync>) {
        self.screen_size_provider = Some(provider);
        // Clear cached screen size to force recalculation with new provider
        self.cached_screen_size = None;
        self.screen_size_failed = false;
        
        // Immediately update screen ratio with actual screen size
        let (screen_width, screen_height) = self.get_actual_screen_size();
        let new_screen_ratio = screen_width / screen_height;
        if (new_screen_ratio - self.screen_ratio).abs() > 0.01 {
            info!("Screen size provider set - updating ratio from {:.3} to {:.3} ({}x{})",
                  self.screen_ratio, new_screen_ratio, screen_width, screen_height);
            self.screen_ratio = new_screen_ratio;
            self.update_square_corners();
        }
    }

    /// Helper: Wrap text at specified width
    fn wrap_text(text: &str, max_width: usize) -> String {
        if text.len() <= max_width {
            return text.to_string();
        }

        let mut result = String::new();
        let mut current_line = String::new();

        for word in text.split_whitespace() {
            if current_line.is_empty() {
                // First word on line
                if word.len() > max_width {
                    // Word itself is too long, hard break it
                    result.push_str(&word[..max_width]);
                    result.push('\n');
                    current_line = word[max_width..].to_string();
                } else {
                    current_line = word.to_string();
                }
            } else if current_line.len() + 1 + word.len() <= max_width {
                // Word fits on current line
                current_line.push(' ');
                current_line.push_str(word);
            } else {
                // Word doesn't fit, start new line
                result.push_str(&current_line);
                result.push('\n');

                if word.len() > max_width {
                    // Word itself is too long, hard break it
                    result.push_str(&word[..max_width]);
                    result.push('\n');
                    current_line = word[max_width..].to_string();
                } else {
                    current_line = word.to_string();
                }
            }
        }

        // Add remaining text
        if !current_line.is_empty() {
            result.push_str(&current_line);
        }

        result
    }

    fn show_navigation_menu(&mut self, ctx: &egui::Context) {
        if !self.menu_open {
            return;
        }

        // Get current state from database
        // has_next_available is always true because download_and_set_next_wallpaper_sync auto-downloads if needed
        #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
        let (has_next_available, can_keep, can_blacklist, has_kept_wallpapers, current_title, wallpaper_status) = {
            match self.get_menu_state() {
                Ok(state) => state,
                Err(e) => {
                    error!("Failed to get menu state: {}", e);
                    (true, false, false, false, String::new(), String::new())
                }
            }
        };

        #[cfg(any(target_os = "android", target_arch = "wasm32"))]
        let (has_next_available, can_keep, can_blacklist, has_kept_wallpapers, current_title, _wallpaper_status) =
            (true, false, false, false, String::new(), String::new());

        let cache_dir_item = menu_item(&format!("{}", tr!("tray-cache-dir")))
            .leading_icon("folder_open")
            .on_click(|| {
                MENU_CACHE_DIR.store(true, Ordering::Relaxed);
            });

        let next_market_text = {
            #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
            {
                format!("{}\n{}", tr!("tray-next-market"), wallpaper_status)
            }
            #[cfg(any(target_os = "android", target_arch = "wasm32"))]
            {
                format!("{}", tr!("tray-next-market"))
            }
        };
        let next_market_item = if has_next_available {
            menu_item(&next_market_text)
                .leading_icon("skip_next")
                .on_click(|| {
                    MENU_NEXT_MARKET.store(true, Ordering::Relaxed);
                })
        } else {
            menu_item(&next_market_text)
                .leading_icon("skip_next")
                .enabled(false)
        };

        // Display current wallpaper title (non-clickable)
        let current_title_display = if !current_title.is_empty() {
            // Wrap title at 33 characters total (including emoji)
            // The emoji takes ~2 chars, so use 31 for the actual text
            let wrapped_title = Self::wrap_text(&current_title, 31);
            // Add emoji to first line only, then the wrapped content
            if wrapped_title.contains('\n') {
                // Multi-line: emoji on first line only
                format!("📷 {}", wrapped_title)
            } else {
                // Single line: emoji + title
                format!("📷 {}", wrapped_title)
            }
        } else {
            format!("📷 {}", tr!("tray-no-wallpaper"))
        };
        let current_title_item = menu_item(&current_title_display)
            .leading_icon("image")
            .enabled(false); // Non-clickable, for display only

        let keep_text = if can_keep && !current_title.is_empty() {
            // Wrap text at 33 characters to prevent overflow
            let base_text = tr!("tray-keep-current");
            let wrapped_title = Self::wrap_text(&current_title, 33);
            format!("{}\n{}", base_text, wrapped_title)
        } else {
            format!("{}", tr!("tray-keep-current"))
        };
        let keep_current_item = if can_keep {
            menu_item(&keep_text)
                .leading_icon("star")
                .on_click(|| {
                    MENU_KEEP_CURRENT.store(true, Ordering::Relaxed);
                })
        } else {
            menu_item(&keep_text)
                .leading_icon("star")
                .enabled(false)
        };

        let blacklist_text = if can_blacklist && !current_title.is_empty() {
            // Wrap text at 33 characters to prevent overflow
            let base_text = tr!("tray-blacklist-current");
            let wrapped_title = Self::wrap_text(&current_title, 33);
            format!("{}\n{}", base_text, wrapped_title)
        } else {
            format!("{}", tr!("tray-blacklist-current"))
        };
        let blacklist_current_item = if can_blacklist {
            menu_item(&blacklist_text)
                .leading_icon("block")
                .on_click(|| {
                    MENU_BLACKLIST_CURRENT.store(true, Ordering::Relaxed);
                })
        } else {
            menu_item(&blacklist_text)
                .leading_icon("block")
                .enabled(false)
        };

        let random_favorite_item = if has_kept_wallpapers {
            menu_item(&format!("{}", tr!("tray-random-favorite")))
                .leading_icon("casino")
                .on_click(|| {
                    MENU_RANDOM_FAVORITE.store(true, Ordering::Relaxed);
                })
        } else {
            menu_item(&format!("{}", tr!("tray-random-favorite")))
                .leading_icon("casino")
                .enabled(false)
        };

        // Install/Uninstall menu item (desktop only)
        #[cfg(not(target_os = "android"))]
        let install_text = if self.install_status == crate::install_stt::InstallStatus::Installed {
            format!("{}", tr!("uninstall"))
        } else {
            format!("{}", tr!("install"))
        };
        #[cfg(not(target_os = "android"))]
        let install_item = menu_item(&install_text)
            .leading_icon("download")
            .on_click(|| {
                MENU_INSTALL.store(true, Ordering::Relaxed);
            });

        let quit_item = menu_item(&format!("{}", tr!("tray-quit")))
            .leading_icon("exit_to_app")
            .on_click(|| {
                MENU_QUIT.store(true, Ordering::Relaxed);
            });

        let mut menu_builder = menu("topappbar_nav_menu", &mut self.menu_open)
            .item(cache_dir_item)
            .item(next_market_item)
            .item(current_title_item) // Current wallpaper title
            .item(keep_current_item)
            .item(blacklist_current_item)
            .item(random_favorite_item);

        // Add install item for desktop only
        #[cfg(not(target_os = "android"))]
        {
            menu_builder = menu_builder.item(install_item);
        }

        menu_builder = menu_builder.item(quit_item);

        if let Some(rect) = self.menu_anchor_rect {
            menu_builder = menu_builder.anchor_rect(rect);
        }

        menu_builder.show(ctx);
    }

    fn show_bing_loading_dialog(&mut self, ctx: &egui::Context) {
        if self.bing_loading_dialog_open {
            use egui_material3::dialog;

            // Update status from shared progress if available
            if let Some(ref progress) = self.bing_loading_progress {
                if let Ok(status) = progress.lock() {
                    self.bing_loading_status = status.clone();
                }
            }

            dialog(
                "bing_loading_dialog",
                &tr!("dialog-loading-images"),
                &mut self.bing_loading_dialog_open,
            )
            .content(|ui, _open| {
                ui.vertical_centered(|ui| {
                    ui.set_max_width(400.0);
                    ui.add_space(20.0);
                    ui.label(&self.bing_loading_status);
                    ui.add_space(10.0);
                    ui.spinner();
                    ui.add_space(20.0);
                });
            })
            .show(ctx);

            // Request repaint to keep dialog updating
            ctx.request_repaint();
        }
    }

    fn set_wallpaper_from_bytes_internal(&self, image_bytes: &[u8]) -> std::io::Result<bool> {
        if let Some(ref setter) = self.wallpaper_setter {
            // Android: Use injected wallpaper setter
            setter.set_wallpaper_from_bytes(image_bytes)
        } else {
            // Desktop: Use api_setwallpaper module directly
            #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
            {
                match crate::api_setwallpaper::set_wallpaper_from_bytes(image_bytes) {
                    Ok(_) => Ok(true),
                    Err(e) => Err(std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
                }
            }
            #[cfg(any(target_os = "android", target_arch = "wasm32"))]
            {
                Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "No wallpaper setter available"
                ))
            }
        }
    }

    fn get_screen_size_internal(&self) -> (i32, i32) {
        if let Some(ref provider) = self.screen_size_provider {
            provider.get_screen_size().unwrap_or((1080, 1920))
        } else {
            // Fallback based on platform
            #[cfg(target_os = "android")]
            {
                (1080, 1920) // Default Android resolution
            }
            #[cfg(not(target_os = "android"))]
            {
(1920, 1080) // Fallback for non-Android
            }
        }
    }

    fn update_square_corners(&mut self) {
        // Get actual screen dimensions for rectangle calculation
        let (screen_width, screen_height) = self.get_actual_screen_size();
        info!("Updating square corners with screen: {}x{}, center: {:?}, factor: {}", 
              screen_width, screen_height, self.square_center, self.square_size_factor);
        
        // Ensure screen ratio is valid
        if self.screen_ratio <= 0.0 {
            self.screen_ratio = screen_width / screen_height; // Use actual screen ratio
        }
        
        // Ensure size factor is valid
        if self.square_size_factor <= 0.0 {
            self.square_size_factor = 0.3; // Default to 30% of screen size
        }
        
        // Create a rectangle that matches screen aspect ratio and actual dimensions
        // Size factor now represents the percentage of screen size to use
        let rect_width = screen_width * self.square_size_factor;
        let _rect_height = screen_height * self.square_size_factor;
        
        // Ensure rectangle maintains screen aspect ratio
        let corrected_height = rect_width / self.screen_ratio;
        let final_width = rect_width;
        let final_height = corrected_height;
        
        let half_width = final_width / 2.0;
        let half_height = final_height / 2.0;
        
        self.square_corners = [
            pos2(self.square_center.x - half_width, self.square_center.y - half_height), // Top-left
            pos2(self.square_center.x + half_width, self.square_center.y - half_height), // Top-right
            pos2(self.square_center.x + half_width, self.square_center.y + half_height), // Bottom-right
            pos2(self.square_center.x - half_width, self.square_center.y + half_height), // Bottom-left
        ];
        info!("Updated square corners: {:?}", self.square_corners);
    }
    
    fn update_screen_ratio(&mut self, _ui: &egui::Ui) {
        // Get actual screen ratio from device screen dimensions
        let (screen_width, screen_height) = self.get_actual_screen_size();
        let new_screen_ratio = if screen_height > 0.0 {
            (screen_width / screen_height).max(0.1) // Ensure minimum ratio
        } else {
            16.0 / 9.0 // Fallback ratio
        };
        
        if (new_screen_ratio - self.screen_ratio).abs() > 0.01 {
            info!("Updating screen ratio from {:.3} to {:.3} ({}x{})", 
                  self.screen_ratio, new_screen_ratio, screen_width, screen_height);
            self.screen_ratio = new_screen_ratio;
            self.update_square_corners();
        }
    }
    
    fn render_square_shape(&mut self, ui: &mut egui::Ui, available_rect: Rect) -> egui::Response {
        let (response, painter) = ui.allocate_painter(available_rect.size(), Sense::hover());
        
        let to_screen = emath::RectTransform::from_to(
            Rect::from_min_size(Pos2::ZERO, response.rect.size()),
            response.rect,
        );
        
        // Handle mouse wheel for size adjustment when hovering over the image area
        if response.hovered() {
            let events = ui.ctx().input(|i| i.events.clone());
            for event in &events {
                if let egui::Event::MouseWheel { delta, .. } = event {
                    let zoom = delta.y as f32;
                    if zoom.abs() > 0.0001 {
                        let proposed_size_factor = (self.square_size_factor + zoom * 0.05).max(0.05).min(1.0);
                        
                        // Constrain size to keep rectangle within image bounds
                        // Use actual screen dimensions for rectangle calculation
                        let (screen_width, screen_height) = self.get_actual_screen_size();
                        let proposed_width = screen_width * proposed_size_factor;
                        let proposed_height = proposed_width / self.screen_ratio;
                        
                        // Calculate maximum size that fits within image bounds given current center
                        let _half_width = proposed_width / 2.0;
                        let _half_height = proposed_height / 2.0;
                        
                        // Calculate maximum allowed size based on current center position
                        let max_width_from_center = ((available_rect.width() - self.square_center.x).min(self.square_center.x) * 2.0).max(0.0);
                        let max_height_from_center = ((available_rect.height() - self.square_center.y).min(self.square_center.y) * 2.0).max(0.0);
                        
                        let max_size_by_width = if screen_width > 0.0 { max_width_from_center / screen_width } else { 1.0 };
                        let max_size_by_height = if screen_height > 0.0 { max_height_from_center / screen_height } else { 1.0 };
                        
                        let max_size_factor = max_size_by_width.min(max_size_by_height);
                        let constrained_size_factor = proposed_size_factor.min(max_size_factor);
                        
                        if constrained_size_factor != self.square_size_factor {
                            self.square_size_factor = constrained_size_factor;
                            self.update_square_corners();
                            ui.ctx().request_repaint();
                        }
                    }
                }
            }
        }
        
        // Make the entire square draggable (not just corners)
        let square_rect = Rect::from_two_pos(
            to_screen.transform_pos(self.square_corners[0]), 
            to_screen.transform_pos(self.square_corners[2])
        );
        let square_id = response.id.with("square_drag");
        let square_response = ui.interact(square_rect, square_id, Sense::drag());
        
        if square_response.dragged() && self.dragging_corner.is_none() {
            let delta = square_response.drag_delta();
            let new_center_screen = to_screen.transform_pos(self.square_center) + delta;
            let new_center = to_screen.inverse().transform_pos(new_center_screen);
            
            // Constrain center to keep rectangle within image bounds
            let (screen_width, _screen_height) = self.get_actual_screen_size();
            let rect_width = screen_width * self.square_size_factor;
            let rect_height = rect_width / self.screen_ratio;
            let half_width = rect_width / 2.0;
            let half_height = rect_height / 2.0;
            
            // Calculate valid bounds for the center to keep rectangle inside image
            let min_x = half_width;
            let max_x = (available_rect.width() - half_width).max(min_x);
            let min_y = half_height;
            let max_y = (available_rect.height() - half_height).max(min_y);
            
            let constrained_center = pos2(
                new_center.x.clamp(min_x, max_x),
                new_center.y.clamp(min_y, max_y),
            );
            
            self.square_center = constrained_center;
            self.update_square_corners();
            ui.ctx().request_repaint();
        }
        
        let corner_radius = 8.0;
        let mut corner_shapes = Vec::new();
        let mut needs_update = false;
        let mut new_size_factor = self.square_size_factor;
        
        // Get screen size once before the loop to avoid borrowing conflicts
        let (screen_width, screen_height) = self.get_actual_screen_size();
        
        // Handle corner dragging - similar to paint_bezier.rs
        for (i, corner) in self.square_corners.iter_mut().enumerate() {
            let corner_in_screen = to_screen.transform_pos(*corner);
            let corner_rect = Rect::from_center_size(corner_in_screen, Vec2::splat(2.0 * corner_radius));
            let corner_id = response.id.with(i);
            let corner_response = ui.interact(corner_rect, corner_id, Sense::drag());

            if corner_response.drag_started() {
                self.dragging_corner = Some(i);
            }
            
            if corner_response.dragged() && self.dragging_corner == Some(i) {
                // Calculate new size based on drag distance from center, maintaining screen ratio
                let center_in_screen = to_screen.transform_pos(self.square_center);
                let drag_pos = corner_response.interact_pointer_pos().unwrap_or(corner_in_screen);
                
                // Calculate the current distance and the base distance for the current size
                let current_distance = (drag_pos - center_in_screen).length();
                
                // Calculate base distance from current rectangle size to maintain proportional scaling
                let current_width = screen_width * self.square_size_factor;
                let current_height = current_width / self.screen_ratio;
                let current_base_distance = (current_width * current_width + current_height * current_height).sqrt() / 2.0;
                
                // Scale factor based on ratio of current to base distance
                let scale_ratio = if current_base_distance > 0.0 {
                    current_distance / current_base_distance
                } else {
                    1.0
                };
                
                let proposed_size_factor = (self.square_size_factor * scale_ratio).max(0.05).min(1.0);
                
                // Constrain size to keep rectangle within image bounds
                let proposed_width = screen_width * proposed_size_factor;
                let proposed_height = proposed_width / self.screen_ratio;
                
                // Calculate maximum size that fits within image bounds given current center
                let half_width = proposed_width / 2.0;
                let half_height = proposed_height / 2.0;
                
                // Check if proposed size would go outside bounds
                let _left_bound = self.square_center.x - half_width;
                let _right_bound = self.square_center.x + half_width;
                let _top_bound = self.square_center.y - half_height;
                let _bottom_bound = self.square_center.y + half_height;
                
                // Calculate maximum allowed size based on current center position
                let max_width_from_center = ((available_rect.width() - self.square_center.x).min(self.square_center.x) * 2.0).max(0.0);
                let max_height_from_center = ((available_rect.height() - self.square_center.y).min(self.square_center.y) * 2.0).max(0.0);
                
                let max_size_by_width = if screen_width > 0.0 { max_width_from_center / screen_width } else { 1.0 };
                let max_size_by_height = if screen_height > 0.0 { max_height_from_center / screen_height } else { 1.0 };
                
                let max_size_factor = max_size_by_width.min(max_size_by_height);
                new_size_factor = proposed_size_factor.min(max_size_factor);
                needs_update = true;
                ui.ctx().request_repaint();
            }
            
            if corner_response.drag_stopped() {
                self.dragging_corner = None;
            }

            let corner_in_screen = to_screen.transform_pos(*corner);
            let stroke = ui.style().interact(&corner_response).fg_stroke;

            // Create corner handle shape
            corner_shapes.push(Shape::circle_stroke(corner_in_screen, corner_radius, stroke));
        }
        
        // Apply updates after the loop to avoid borrowing conflicts
        if needs_update {
            self.square_size_factor = new_size_factor;
            
            // After resizing, ensure center is still within bounds
            let (screen_width, _screen_height) = self.get_actual_screen_size();
            let rect_width = screen_width * self.square_size_factor;
            let rect_height = rect_width / self.screen_ratio;
            let half_width = rect_width / 2.0;
            let half_height = rect_height / 2.0;
            
            // Recalculate bounds and constrain center if necessary
            let min_x = half_width;
            let max_x = (available_rect.width() - half_width).max(min_x);
            let min_y = half_height;
            let max_y = (available_rect.height() - half_height).max(min_y);
            
            self.square_center = pos2(
                self.square_center.x.clamp(min_x, max_x),
                self.square_center.y.clamp(min_y, max_y),
            );
            
            self.update_square_corners();
        }

        // Draw the rectangle maintaining screen ratio
        let corners_in_screen: Vec<Pos2> = self.square_corners
            .iter()
            .map(|p| to_screen.transform_pos(*p))
            .collect();

        // Create rectangle shape that maintains screen ratio
        if corners_in_screen.len() == 4 {
            let rect = Rect::from_two_pos(corners_in_screen[0], corners_in_screen[2]);
            let square_fill = egui::Color32::from_rgb(50, 100, 150).linear_multiply(0.3);
            let square_stroke = Stroke::new(2.0_f32, egui::Color32::from_rgb(25, 200, 100));
            
            // Draw filled rectangle
            painter.add(Shape::rect_filled(rect, 2.0, square_fill));
            // Draw stroke rectangle
            painter.add(Shape::rect_stroke(rect, 2.0, square_stroke, StrokeKind::Outside));
        }

        // Draw corner handles on top
        painter.extend(corner_shapes);

        response
    }

    fn initialize_rectangle_for_image(&mut self, image_rect: Rect, screen_size: Vec2) {
        let image_width = image_rect.width();
        let image_height = image_rect.height();
        let screen_aspect_ratio = screen_size.x / screen_size.y;
        
        // Update the screen ratio to use actual screen dimensions
        self.screen_ratio = screen_aspect_ratio;
        
        // Determine if image is bigger than screen (considering display scale)
        let display_scale_factor = 0.8; // Allow rectangle to be 80% of screen size max
        let max_rect_width = screen_size.x * display_scale_factor;
        let max_rect_height = screen_size.y * display_scale_factor;
        
        let image_bigger_than_display = image_width > max_rect_width || image_height > max_rect_height;
        
        let (rect_width, rect_height) = if image_bigger_than_display {
            // Image is bigger than manageable screen area - use screen ratio and fit to display area
            info!("Image ({:.0}x{:.0}) is bigger than display area ({:.0}x{:.0}), using screen aspect ratio", 
                  image_width, image_height, max_rect_width, max_rect_height);
            
            // Fit rectangle to screen ratio within the image bounds
            let screen_ratio_width = max_rect_width.min(image_width);
            let screen_ratio_height = screen_ratio_width / screen_aspect_ratio;
            
            // If height would exceed image bounds, recalculate from height
            if screen_ratio_height > image_height {
                let height = image_height.min(max_rect_height);
                let width = height * screen_aspect_ratio;
                (width, height)
            } else {
                (screen_ratio_width, screen_ratio_height)
            }
        } else {
            // Image is smaller than display area - use full image size with screen ratio constraint
            info!("Image ({:.0}x{:.0}) fits in display area ({:.0}x{:.0}), using image size with screen aspect ratio", 
                  image_width, image_height, max_rect_width, max_rect_height);
            
            // Try to use image width first with screen aspect ratio
            let width_based_height = image_width / screen_aspect_ratio;
            if width_based_height <= image_height {
                (image_width, width_based_height)
            } else {
                // Use image height and calculate width with screen aspect ratio
                let height_based_width = image_height * screen_aspect_ratio;
                (height_based_width, image_height)
            }
        };
        
        // Center the rectangle in the image (use coordinates relative to image rect, not screen)
        let center_x = image_width / 2.0;
        let center_y = image_height / 2.0;
        
        // Update the rectangle center relative to the image area
        self.square_center = pos2(center_x, center_y);
        
        // Update size factor based on new dimensions (relative to actual screen width)
        let (screen_width, _screen_height) = self.get_actual_screen_size();
        self.square_size_factor = rect_width / screen_width;
        
        info!("Initialized rectangle: center=({:.1},{:.1}), size=({:.1}x{:.1}), factor={:.2}",
              self.square_center.x, self.square_center.y, rect_width, rect_height, self.square_size_factor);
        
        self.update_square_corners();
    }

    fn get_initial_screen_size() -> (f32, f32) {
        // Static fallback when no service is available yet
        // Use a more conservative ratio that will be updated when actual screen size is detected
        #[cfg(target_os = "android")]
        {
            (1080.0, 2340.0) // Modern Android resolution (closer to actual device ratio)
        }
        
        #[cfg(not(target_os = "android"))]
        {
(1920.0, 1080.0) // Fallback for non-Android
        }
    }

    fn get_actual_screen_size(&mut self) -> (f32, f32) {
        // Return cached value if available
        if let Some(cached) = self.cached_screen_size {
            return cached;
        }
        
        // If screen size detection previously failed, don't retry
        if self.screen_size_failed {
            return (1080.0, 1920.0); // Default mobile resolution
        }
        
        #[cfg(target_os = "android")]
        {
            let screen_size = self.get_screen_size_internal();
            let result = (screen_size.0 as f32, screen_size.1 as f32);
            self.cached_screen_size = Some(result);
            result
        }
        
        #[cfg(not(target_os = "android"))]
        {
            // For desktop platforms, use the default desktop resolution
            let result = (1920.0, 1080.0); // Default desktop resolution
            self.cached_screen_size = Some(result);
            result
        }
    }

    /// Load the current wallpaper from CalcBingimage into the main panel
    fn load_current_wallpaper_to_main_panel(&mut self) {
        #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
        let current_path: Option<std::path::PathBuf> = None; // DISABLED: tray_logic removed

        #[cfg(any(target_os = "android", target_arch = "wasm32"))]
        let current_path: Option<std::path::PathBuf> = None;

        if let Some(current_path) = current_path {
            info!("Loading current wallpaper to main panel: {:?}", current_path);

            // Extract filename stem (without extension) to match with carousel images
            let filename_stem = current_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();

            // Read the image file
            match std::fs::read(&current_path) {
                Ok(image_bytes) => {
                    #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
                    let title = String::from("Current Wallpaper"); // DISABLED: tray_logic removed

                    #[cfg(any(target_os = "android", target_arch = "wasm32"))]
                    let title = String::from("Current Wallpaper");

                    // Try to find the matching carousel image by extracting the ID from URL
                    // Filename is generated from URL: url.split("th?id=").nth(1).and_then(|s| s.split('_').next())
                    // So we match carousel images by extracting the same ID pattern
                    let matching_carousel = self.carousel_images.iter()
                        .find(|img| {
                            // Extract ID from carousel image's full_url
                            let carousel_id = img.full_url
                                .split("th?id=")
                                .nth(1)
                                .and_then(|s| s.split('_').next())
                                .or_else(|| img.full_url.split("th?id=").nth(1).and_then(|s| s.split('&').next()));

                            // Check if the extracted ID matches the filename stem
                            if let Some(id) = carousel_id {
                                id == filename_stem
                            } else {
                                false
                            }
                        });

                    let carousel_image = if let Some(carousel_img) = matching_carousel {
                        // Use the carousel image's HTTP URLs for caching
                        // This prevents duplicate downloads when clicking the carousel image
                        info!("Found matching carousel image for '{}', using HTTP URL for cache: {}", filename_stem, carousel_img.full_url);
                        CarouselImage {
                            title: carousel_img.title.clone(),
                            copyright: carousel_img.copyright.clone(),
                            copyright_link: carousel_img.copyright_link.clone(),
                            base_url: carousel_img.base_url.clone(),
                            thumbnail_url: carousel_img.thumbnail_url.clone(),
                            full_url: carousel_img.full_url.clone(),
                            image_bytes: Some(image_bytes.clone()),
                            status: carousel_img.status.clone(),
                        }
                    } else {
                        // Fallback: create from file if no matching carousel image found
                        info!("No matching carousel image found for '{}', using file:// URL", filename_stem);
                        let file_url = format!("file://{}", current_path.display());
                        CarouselImage {
                            title: title.clone(),
                            copyright: String::new(),
                            copyright_link: String::new(),
                            base_url: file_url.clone(),
                            thumbnail_url: String::new(),
                            full_url: file_url,
                            image_bytes: Some(image_bytes.clone()),
                            status: None,
                        }
                    };

                    // Set it as the main panel image
                    self.main_panel_image = Some(carousel_image.clone());
                    self.reset_rectangle_for_new_image = true;

                    // Cache it with the HTTP URL (or file:// URL if no match found)
                    // This allows carousel clicks to use the cached image instead of downloading again
                    self.image_cache.insert(carousel_image.full_url.clone(), carousel_image);

                    info!("Current wallpaper loaded to main panel: {}", title);
                }
                Err(e) => {
                    error!("Failed to read wallpaper file {:?}: {}", current_path, e);
                }
            }
        }
    }

    fn has_next_wallpaper_available(&self) -> bool {
        // DISABLED: tray_logic removed
        false
    }
    
    /// Validates and resolves a potentially relative URL to an absolute URL
    /// Returns None if the URL is malformed or invalid
    fn resolve_url(url: &str) -> Option<String> {
        // Check for empty or whitespace-only URLs
        let trimmed = url.trim();
        if trimmed.is_empty() {
            error!("Empty URL provided");
            return None;
        }
        
        // Check for obviously malformed URLs
        if trimmed.contains('\n') || trimmed.contains('\r') || trimmed.contains('\t') {
            error!("Malformed URL contains control characters: {}", trimmed);
            return None;
        }
        
        let resolved_url = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            // Already an absolute URL
            trimmed.to_string()
        } else if trimmed.starts_with("//") {
            // Protocol-relative URL, add https:
            format!("https:{}", trimmed)
        } else if trimmed.starts_with("/") {
            // Absolute path, add Bing domain
            format!("https://www.bing.com{}", trimmed)
        } else {
            // Log suspicious relative paths and reject them
            error!("Suspicious relative URL that may be malformed: {}", trimmed);
            return None;
        };
        
        // Basic validation of the resolved URL
        if resolved_url.len() > 2048 {
            error!("URL too long (>2048 chars): {}", resolved_url);
            return None;
        }
        
        // Check for basic URL structure
        if !resolved_url.contains("://") {
            error!("Malformed URL missing protocol: {}", resolved_url);
            return None;
        }
        
        Some(resolved_url)
    }

    // Check if a market code was visited within the last 7 days
    fn is_market_code_recent(&self, market_code: &str) -> bool {
        if let Some(&last_visit) = self.market_code_timestamps.get(market_code) {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64;
            let seven_days_ago = now - (7 * 24 * 60 * 60); // 7 days in seconds
            last_visit > seven_days_ago
        } else {
            false
        }
    }

    // Update the timestamp for a market code
    fn update_market_code_timestamp(&mut self, market_code: &str) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        self.market_code_timestamps.insert(market_code.to_string(), now);
    }

    // Load market code timestamps from bingtray-core (removed - functions deleted)
    fn load_market_code_timestamps(&mut self) {
        info!("Market code loading functions removed - no-op");
    }

    // Save market code timestamps to bingtray-core (removed - functions deleted)
    fn save_market_code_timestamps(&self) {
        info!("Market code saving functions removed - no-op");
    }

    /// Check for updates from GitHub
    fn check_for_update(&mut self) {
        self.update_checking = true;
        self.update_status.clear();
        self.update_available = false;

        #[cfg(not(target_os = "windows"))]
        match crate::install::check_update() {
            Ok(info) => {
                self.update_checking = false;
                if info.available {
                    self.update_available = true;
                    // Store update info for later use
                    self.update_download_url = info.download_url.clone();
                    self.update_current_version = info.current_version.clone();
                    self.update_latest_version = info.latest_version.clone();
                    self.update_status = format!("{} → {}", info.current_version, info.latest_version);
                } else {
                    self.update_status = tr!("up-to-date").to_string();
                }
            }
            Err(e) => {
                self.update_checking = false;
                self.update_status = format!("{}: {}", tr!("update-error"), e);
            }
        }

        #[cfg(target_os = "windows")]
        {
            self.update_checking = false;
            self.update_status = "Please download updates manually from GitHub".to_string();
        }
    }

    /// Perform update
    fn perform_update(&mut self) {
        // Clear the dialog flag first to prevent repeated calls
        self.dlg_about.do_perform_update = false;

        // Check if we have update info stored from check_for_update()
        if !self.update_available || self.update_download_url.is_empty() {
            #[cfg(not(target_os = "android"))]
            {
                // Only show error dialog if this is a genuine attempt (dialog still open)
                // Don't warn if state was just cleared from a successful update
                if self.dlg_about.open {
                    let msg = if !self.update_available {
                        "No update available. Please check for updates first.".to_string()
                    } else {
                        format!("Update information incomplete (missing download URL). Please check for updates again.\nStatus: {}", self.update_status)
                    };
                    log::warn!("Update aborted: update_available={}, download_url_empty={}",
                        self.update_available, self.update_download_url.is_empty());
                    self.install_message = msg;
                    self.install_dialog_open = true;
                }
            }
            return;
        }

        #[cfg(not(any(target_os = "android", target_os = "windows")))]
        {
            use crate::install_stt::InstallResult;

            let tmp_dir = if let Some(ref cfg) = self.config {
                cfg.cached_dir.join("tmp")
            } else {
                std::path::PathBuf::from("./tmp")
            };

            log::info!("Starting update download from: {}", self.update_download_url);
            log::info!("Temporary directory: {}", tmp_dir.display());

            // Use the stored download URL and version from check_for_update()
            match crate::install::do_update(&self.update_download_url, &self.update_latest_version, &tmp_dir) {
                InstallResult::Success(msg) => {
                    log::info!("Update successful: {}", msg);
                    self.install_message = msg;
                    self.update_available = false;
                    self.update_status.clear();
                    self.update_download_url.clear();
                    self.dlg_about.close();

                    // Give the filesystem time to sync before checking status
                    log::debug!("Waiting for filesystem to sync after update...");
                    std::thread::sleep(std::time::Duration::from_millis(200));

                    // Refresh install status with retries (same logic as install)
                    let old_status = self.install_status.clone();
                    let mut retries = 3;
                    loop {
                        log::debug!("Checking install status after update (attempt {}/{})", 4 - retries, 3);
                        let new_status = crate::install::check_install();

                        // After update, status should still be Installed (just newer version)
                        let status_is_correct = new_status == crate::install_stt::InstallStatus::Installed;

                        if status_is_correct || retries == 0 {
                            log::info!("Install status after update: {:?} -> {:?}", old_status, new_status);
                            self.install_status = new_status;
                            break;
                        }

                        // Status not as expected, wait and retry
                        log::warn!("Install status check unexpected, retrying... ({} retries left)", retries);
                        std::thread::sleep(std::time::Duration::from_millis(300));
                        retries -= 1;
                    }

                    if retries == 0 {
                        log::error!("Install status check failed after all retries!");
                        self.install_message = format!("{}\n\nNote: Status may not have updated correctly. Please restart the application.", self.install_message);
                    }
                }
                InstallResult::Error(err) => {
                    log::error!("Update failed: {}", err);
                    self.install_message = format!("Error: {}", err);
                }
            }
            self.install_dialog_open = true;
        }

        #[cfg(target_os = "android")]
        {
            // On Android, open browser to download page using stored URL
            if let Err(e) = webbrowser::open(&self.update_download_url) {
                log::error!("Failed to open browser for update download: {}", e);
                self.update_status = format!("Failed to open browser: {}", e);
            } else {
                log::info!("Opened browser for update download");
                self.dlg_about.close();
            }
        }
    }

    /// Show install dialog (desktop only)
    #[cfg(not(target_os = "android"))]
    fn show_install_dialog(&mut self, ctx: &egui::Context) {
        if !self.install_dialog_open {
            return;
        }

        let mut close_clicked = false;

        egui::Window::new(tr!("install"))
            .id(egui::Id::new("install_dialog"))
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.label(&self.install_message);
                ui.add_space(8.0);

                if ui.button(tr!("ok")).clicked() {
                    close_clicked = true;
                }
            });

        if close_clicked {
            self.install_dialog_open = false;
        }
    }

    /// Perform install or uninstall action based on current status
    #[cfg(not(target_os = "android"))]
    fn perform_install_action(&mut self) {
        use crate::install_stt::InstallResult;

        // Prevent concurrent operations
        if self.install_in_progress {
            log::warn!("Install operation already in progress, ignoring duplicate request");
            return;
        }

        self.install_in_progress = true;
        log::info!("Performing install action, current status: {:?}", self.install_status);

        let result = if self.install_status == crate::install_stt::InstallStatus::Installed {
            log::info!("Uninstalling...");
            crate::install::do_uninstall()
        } else {
            log::info!("Installing...");
            crate::install::do_install()
        };

        match result {
            InstallResult::Success(msg) => {
                log::info!("Operation succeeded: {}", msg);
                self.install_message = msg;

                // Give the filesystem time to sync before checking status
                // This is especially important on Windows where file operations may be asynchronous
                log::debug!("Waiting for filesystem to sync...");
                std::thread::sleep(std::time::Duration::from_millis(200));

                // Refresh install status with retries
                let mut retries = 3;
                loop {
                    log::debug!("Checking install status (attempt {}/{})", 4 - retries, 3);
                    let new_status = crate::install::check_install();

                    // Check if status changed as expected
                    let status_changed_correctly = match self.install_status {
                        crate::install_stt::InstallStatus::Installed => {
                            // Was installed, should now be NotInstalled after uninstall
                            new_status == crate::install_stt::InstallStatus::NotInstalled
                        }
                        crate::install_stt::InstallStatus::NotInstalled => {
                            // Was not installed, should now be Installed after install
                            new_status == crate::install_stt::InstallStatus::Installed
                        }
                        crate::install_stt::InstallStatus::Unknown => {
                            // Unknown status - just accept whatever the new status is
                            true
                        }
                    };

                    if status_changed_correctly || retries == 0 {
                        log::info!("Install status updated: {:?} -> {:?}", self.install_status, new_status);
                        self.install_status = new_status;
                        break;
                    }

                    // Status didn't change, wait and retry
                    log::warn!("Install status didn't change as expected, retrying... ({} retries left)", retries);
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    retries -= 1;
                }

                if retries == 0 {
                    log::error!("Install status check failed after all retries!");
                    self.install_message = format!("{}\n\nNote: Status may not have updated correctly. Please restart the application.", self.install_message);
                }
            }
            InstallResult::Error(err) => {
                log::error!("Operation failed: {}", err);
                self.install_message = format!("Error: {}", err);
            }
        }

        // Reset the in-progress flag
        self.install_in_progress = false;
        self.install_dialog_open = true;
    }
}

impl Drop for BingtrayApp {
    fn drop(&mut self) {
        log::info!("Shutting down BingTrayApp");
        if let Some(ref viewmodel) = self.viewmodel {
            viewmodel.send_command(crate::viewmodel::ViewModelCommand::Shutdown).ok();
        }
    }
}
