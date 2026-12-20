use crate::core::stores::{
    self, HotelRoom, HotelSuggestion, PriceDropRecord, ProxyNode, ProxyScheme, WatchedRoomRecord,
};
use crate::ctrip::profile::CtripUserProfile;
use crate::ctrip::rooms::RoomGroupItem;
use crate::push::gotify::GotifyError;
use crate::ui::anim::{Curve, GrowlStack, Tween};
use crate::ui::gfx::{DecodedImage, ImageCache, Rect};
use crate::ui::pages::chart::ChartState;
use crate::ui::text_input::InputId;
use chrono::{Local, NaiveDate};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NavPage {
    Monitor,
    Accounts,
    Push,
    History,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MonitorSubView {
    Query = 0,
    Monitoring = 1,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ComboKind {
    Priority,
    Theme,
    Language,
    ProxyStrategy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingToggleKind {
    ChartAnimation,
    BadgeNotification,
    RecordHistory,
    EncryptCookies,
    CloseToTray,
    ProxyEnabled,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    TitleBack,
    TitleForward,
    TogglePane,
    TitleMin,
    TitleMax,
    TitleClose,
    Nav(NavPage),
    NavProfile,
    SubView(MonitorSubView),
    ProfileLoginBtn,
    FocusInput(InputId),
    ClearInput(InputId),
    OpenCalendar(bool), // true = check-in
    CalPrevMonth,
    CalNextMonth,
    CalSelectDate(i32, u32, u32),
    FetchRooms,
    ToggleMonitoring,
    HoverRoomImg(usize),
    SwitchRoomImg(usize, isize),
    ToggleExpandRoom(usize),
    AddRoomMonitor(usize, usize),
    AddAvailabilityAlert(usize),
    SearchRecentSelect(i64),
    SearchRecentDelete(i64),
    SearchRecentClear,
    SearchResultSelect(i64),
    SelectWatched(usize),
    RefreshNow,
    ClearWatchedData,
    RemoveWatched,
    StepExpectedPrice(i32),
    NavToPushSettings,
    ToggleJitter,
    AccountsAddToggle,
    AccountsOverflowToggle,
    AccountSwitch(String),
    AccountRemove(String),
    PushToggleSystem,
    PushPickSound,
    PushResetSound,
    PushToggleGotify,
    PushToggleTokenPeek,
    PushTestLocal,
    PushTestGotify,
    HistoryClear,
    OpenCombo(ComboKind),
    SelectCombo(ComboKind, u8),
    SettingToggle(SettingToggleKind),
    SettingClearHistory,
    SettingExportHistory,
    SettingManageProxies,
    SettingOpenPrivacy,
    SettingOpenRepo,
    SettingOpenLogs,
    DialogPrimary,
    DialogSecondary,
    DialogClose,
    DialogToggleCheck,
    ProxyListSelect(usize),
    ProxyAddNew,
    ProxyDeleteSelected,
    ProxyTestSelected,
    ProxyTogglePassPeek,
    ProxyScheme(u8),
    ProfileFlyoutAdd,
    ProfileFlyoutManage,
    ProfileFlyoutSignOut,
    ProfileFlyoutSwitch(String),
    GrowlDismiss(u64),
    BackdropDismiss,
    TeachingTipAction,
    TeachingTipClose,
    QueryCardNeedLogin,
    Noop,
}

#[derive(Clone, Debug)]
pub struct HitRegion {
    pub rect: Rect,
    pub action: Action,
    pub block_scroll: bool,
}

#[derive(Default)]
pub struct HitRegistry {
    pub regions: Vec<HitRegion>,
    pub input_rects: HashMap<InputId, Rect>,
    pub chart_plot_rect: Option<Rect>,
    pub webview_rect: Option<Rect>,
    pub hover_factors: HashMap<Action, f32>,
}

impl HitRegistry {
    pub fn clear(&mut self) {
        self.regions.clear();
        self.input_rects.clear();
        self.chart_plot_rect = None;
        self.webview_rect = None;
        self.hover_factors.clear();
    }

    pub fn sync_hover_factors(&mut self, tweens: &HashMap<Action, Tween>, now: Instant) {
        for (act, tw) in tweens {
            let v = tw.value(now);
            if v > 0.001 || tw.is_active(now) {
                self.hover_factors.insert(act.clone(), v.clamp(0.0, 1.0));
            }
        }
    }

    pub fn hover_factor(&self, hovered: Option<&Action>, act: &Action) -> f32 {
        if let Some(&v) = self.hover_factors.get(act) {
            v
        } else if hovered == Some(act) {
            1.0
        } else {
            0.0
        }
    }

    pub fn push(&mut self, rect: Rect, action: Action) {
        self.regions.push(HitRegion {
            rect,
            action,
            block_scroll: false,
        });
    }

    pub fn push_blocking(&mut self, rect: Rect, action: Action) {
        self.regions.push(HitRegion {
            rect,
            action,
            block_scroll: true,
        });
    }

    pub fn hit_test(&self, x: f32, y: f32) -> Option<&Action> {
        for r in self.regions.iter().rev() {
            if r.rect.contains(x, y) {
                return Some(&r.action);
            }
        }
        None
    }
}

#[derive(Clone, Copy, Debug)]
pub struct BackStep {
    pub page: NavPage,
    pub subview: MonitorSubView,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchDropMode {
    Hidden,
    Recent,
    Prompt,
    Searching,
    Results,
    Empty,
}

#[derive(Clone, Copy, Debug)]
pub struct PopupAnim {
    pub open: bool,
    pub opacity: Tween,
    pub progress: Tween,
}

impl Default for PopupAnim {
    fn default() -> Self {
        Self {
            open: false,
            opacity: Tween::settled(0.0),
            progress: Tween::settled(0.0),
        }
    }
}

impl PopupAnim {
    pub fn open_now(&mut self, now: Instant) {
        if self.open {
            return;
        }
        self.open = true;
        let cur_op = self.opacity.value(now);
        let cur_p = self.progress.value(now);
        self.opacity = Tween::new(cur_op, 1.0, 0, 160, Curve::FluentEaseOut);
        self.progress = Tween::new(cur_p, 1.0, 0, 210, Curve::FluentEaseOut);
    }

    pub fn close_now(&mut self, now: Instant) {
        if !self.open {
            return;
        }
        self.open = false;
        let cur_op = self.opacity.value(now);
        let cur_p = self.progress.value(now);
        self.opacity = Tween::new(cur_op, 0.0, 0, 130, Curve::FastExit);
        self.progress = Tween::new(cur_p, 0.0, 0, 130, Curve::FastExit);
    }

    pub fn is_visible(&self, now: Instant) -> bool {
        self.open || self.opacity.value(now) > 0.01
    }

    pub fn is_animating(&self, now: Instant) -> bool {
        self.opacity.is_active(now) || self.progress.is_active(now)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ToggleId {
    Jitter,
    PushSystem,
    PushGotify,
    Setting(SettingToggleKind),
}

#[derive(Clone, Copy, Debug)]
pub struct RoomCardPosAnim {
    pub x: Tween,
    pub y: Tween,
    pub w: Tween,
    pub hover_dy: Tween,
    pub was_hovered: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TeachingTipKind {
    Onboarding(u8),
    IntervalRisk,
    LoginPrompt,
    ProxyIncomplete,
    QueryRateLimit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TeachingTipPlacement {
    Bottom,
    Top,
    Right,
}

#[derive(Clone, Copy, Debug)]
pub struct TeachingTipState {
    pub active: Option<TeachingTipKind>,
    pub closing_kind: Option<TeachingTipKind>,
    pub anim: PopupAnim,
    pub anchor: Rect,
    pub placement: TeachingTipPlacement,
    pub last_card_rect: Rect,
}

impl Default for TeachingTipState {
    fn default() -> Self {
        Self {
            active: None,
            closing_kind: None,
            anim: PopupAnim::default(),
            anchor: Rect::default(),
            placement: TeachingTipPlacement::Bottom,
            last_card_rect: Rect::default(),
        }
    }
}

impl TeachingTipState {
    pub fn open(&mut self, kind: TeachingTipKind, anchor: Rect, placement: TeachingTipPlacement) {
        let now = Instant::now();
        self.active = Some(kind);
        self.closing_kind = None;
        self.anchor = anchor;
        self.placement = placement;
        // Force a fresh scale-expand entrance even when transitioning directly between steps
        self.anim.open = false;
        self.anim.opacity = Tween::settled(0.0);
        self.anim.progress = Tween::settled(0.0);
        self.anim.open_now(now);
    }

    pub fn close(&mut self) {
        let Some(prev) = self.active.take() else { return };
        self.closing_kind = Some(prev);
        self.anim.close_now(Instant::now());
    }

    pub fn is_light_dismiss(&self) -> bool {
        matches!(
            self.active,
            Some(
                TeachingTipKind::LoginPrompt
                    | TeachingTipKind::ProxyIncomplete
                    | TeachingTipKind::QueryRateLimit
            )
        )
    }
}

#[derive(Clone, Debug)]
pub struct CachedOfferChip {
    pub label: String,
    pub tone: u8,
    pub rel_x: f32,
    pub rel_y: f32,
    pub w: f32,
}

#[derive(Clone, Debug)]
pub struct CachedOfferRow {
    pub height: f32,
    pub btn_w: f32,
    pub left_w: f32,
    pub chips: Vec<CachedOfferChip>,
    pub note_str: String,
    pub note_rel_y: f32,
    pub note_h: f32,
}

#[derive(Clone, Debug)]
pub struct CachedRoomOffers {
    pub total_h: f32,
    pub rows: Vec<CachedOfferRow>,
}

#[derive(Clone, Copy, Debug)]
pub struct RoomImgAnim {
    pub prev_idx: usize,
    pub dir: f32,
    pub slide: Tween,
    pub btn_alpha: Tween,
    pub was_hovered: bool,
}

impl Default for RoomImgAnim {
    fn default() -> Self {
        Self {
            prev_idx: 0,
            dir: 1.0,
            slide: Tween::settled(1.0),
            btn_alpha: Tween::settled(0.0),
            was_hovered: false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ToggleAnim {
    pub on: bool,
    pub knob_pos: Tween,
    pub hover_t: Tween,
    pub was_hovered: bool,
}

pub struct SearchPopupState {
    pub mode: SearchDropMode,
    pub last_mode: SearchDropMode,
    pub anchor: Rect,
    pub last_card_rect: Rect,
    pub results: Vec<HotelSuggestion>,
    pub selected_idx: Option<usize>,
    pub version: u64,
    pub anim: PopupAnim,
    pub height_tween: Tween,
}

impl Default for SearchPopupState {
    fn default() -> Self {
        Self {
            mode: SearchDropMode::Hidden,
            last_mode: SearchDropMode::Hidden,
            anchor: Rect::default(),
            last_card_rect: Rect::default(),
            results: Vec::new(),
            selected_idx: None,
            version: 0,
            anim: PopupAnim::default(),
            height_tween: Tween::settled(56.0),
        }
    }
}

impl SearchPopupState {
    pub fn set_mode(&mut self, mode: SearchDropMode, target_h: f32) {
        let now = Instant::now();
        if mode == SearchDropMode::Hidden {
            self.mode = SearchDropMode::Hidden;
            self.anim.close_now(now);
            return;
        }
        let was_open = self.anim.open;
        self.mode = mode;
        self.last_mode = mode;
        self.anim.open_now(now);
        if !was_open {
            self.height_tween = Tween::settled(target_h);
        } else {
            let cur_h = self.height_tween.value(now);
            if (cur_h - target_h).abs() > 0.5 {
                self.height_tween = Tween::new(cur_h, target_h, 0, 180, Curve::FluentEaseOut);
            }
        }
    }
}

pub struct CalendarPopupState {
    pub open: bool,
    pub is_check_in: bool,
    pub view_year: i32,
    pub view_month: u32,
    pub prev_year: i32,
    pub prev_month: u32,
    pub month_slide: Tween,
    pub month_dir: f32,
    pub anchor: Rect,
    pub anim: PopupAnim,
}

impl Default for CalendarPopupState {
    fn default() -> Self {
        let today = Local::now().date_naive();
        Self {
            open: false,
            is_check_in: true,
            view_year: today.year(),
            view_month: today.month(),
            prev_year: today.year(),
            prev_month: today.month(),
            month_slide: Tween::settled(1.0),
            month_dir: 1.0,
            anchor: Rect::default(),
            anim: PopupAnim::default(),
        }
    }
}

impl CalendarPopupState {
    pub fn set_open(&mut self, open: bool) {
        let now = Instant::now();
        self.open = open;
        if open {
            self.month_slide = Tween::settled(1.0);
            self.anim.open_now(now);
        } else {
            self.anim.close_now(now);
        }
    }
}

use chrono::Datelike;

pub struct ComboPopupState {
    pub open: Option<ComboKind>,
    pub last_kind: Option<ComboKind>,
    pub anchor: Rect,
    pub locked_active_idx: Option<usize>,
    pub anim: PopupAnim,
}

impl Default for ComboPopupState {
    fn default() -> Self {
        Self {
            open: None,
            last_kind: None,
            anchor: Rect::default(),
            locked_active_idx: None,
            anim: PopupAnim::default(),
        }
    }
}

impl ComboPopupState {
    pub fn set_open(&mut self, kind: Option<ComboKind>) {
        let now = Instant::now();
        self.open = kind;
        if let Some(k) = kind {
            self.last_kind = Some(k);
            self.locked_active_idx = None;
            self.anim.open_now(now);
        } else {
            self.anim.close_now(now);
        }
    }
}

pub struct ProfileFlyoutState {
    pub open: bool,
    pub from_bottom: bool,
    pub anchor: Rect,
    pub anim: PopupAnim,
}

impl Default for ProfileFlyoutState {
    fn default() -> Self {
        Self {
            open: false,
            from_bottom: false,
            anchor: Rect::default(),
            anim: PopupAnim::default(),
        }
    }
}

impl ProfileFlyoutState {
    pub fn set_open(&mut self, open: bool) {
        let now = Instant::now();
        self.open = open;
        if open {
            self.anim.open_now(now);
        } else {
            self.anim.close_now(now);
        }
    }
}

#[derive(Clone, Debug)]
pub enum ModalKind {
    PrivacyConsent,
    CloseBehavior { remember: bool },
    SignOutConfirm,
    RemoveAccountConfirm { id: String, label: String },
    ClearWatchedConfirm,
    ClearHistoryConfirm,
    ClearPriceDropsConfirm,
    SessionExpired,
    FetchFailureWarning { count: u32, detail: String, paused_monitor: bool },
    ExpiredRoomsCleaned { summary: String },
    ConvertToPrice { key: String, hotel: String, room: String, stay: String, price: String, offer_details: String, offer: HotelRoom },
    ConvertToAvailability { key: String, hotel: String, room: String, stay: String },
    ProxyEditor(ProxyEditorState),
}

#[derive(Clone, Debug)]
pub struct ProxyEditorState {
    pub nodes: Vec<ProxyNode>,
    pub selected: Option<usize>,
    pub draft_name: String,
    pub draft_scheme: ProxyScheme,
    pub draft_host: String,
    pub draft_port: String,
    pub draft_user: String,
    pub draft_pass: String,
    pub pass_masked: bool,
    pub status_msg: String,
    pub status_is_err: bool,
}

pub enum AppEvent {
    HotelSearchDone {
        version: u64,
        keyword: String,
        items: Vec<HotelSuggestion>,
    },
    RoomsFetched {
        version: u64,
        hotel_id: String,
        cin: NaiveDate,
        cout: NaiveDate,
        res: Result<Vec<HotelRoom>, String>,
    },
    HotelNameFetched {
        version: u64,
        hotel_id: String,
        name: String,
    },
    ProfileFetched {
        version: u64,
        res: Result<Option<CtripUserProfile>, String>,
    },
    ImageReady(DecodedImage),
    ImageFailed(String),
    GotifyTestFinished {
        version: u64,
        res: Result<(), GotifyError>,
    },
    MonitorRefreshDone {
        version: u64,
        results: Vec<MonitorGroupResult>,
        next_delay: Option<Duration>,
    },
    ProxyTestDone {
        index: usize,
        res: Result<u128, String>,
    },
    ToastFallback {
        title: String,
        msg: String,
    },
}

#[derive(Clone, Debug)]
pub struct MonitorGroupResult {
    pub hotel_id: String,
    pub check_in: String,
    pub check_out: String,
    pub res: Result<Vec<HotelRoom>, String>,
}

pub struct ConversionPromptItem {
    pub is_to_price: bool,
    pub key: String,
    pub hotel: String,
    pub room: String,
    pub stay: String,
    pub price: String,
    pub offer_details: String,
    pub offer: Option<HotelRoom>,
}

pub struct AppState {
    pub rt: tokio::runtime::Handle,
    pub evt_tx: Sender<AppEvent>,
    pub hwnd: windows::Win32::Foundation::HWND,
    pub is_dark: bool,
    pub window_active: bool,
    pub active_page: NavPage,
    pub monitor_subview: MonitorSubView,
    pub back_stack: Vec<BackStep>,
    pub forward_stack: Vec<BackStep>,
    pub pane_open: bool,
    pub pane_width: Tween,
    pub subview_indicator: Tween,
    pub subview_hover_q: Tween,
    pub subview_hover_m: Tween,
    pub subview_was_hov_q: bool,
    pub subview_was_hov_m: bool,
    pub nav_pill_top: Tween,
    pub nav_pill_bottom: Tween,
    pub nav_pill_initialized: bool,
    pub nav_pill_in_footer: bool,
    pub nav_icon_pulse_page: Option<NavPage>,
    pub nav_icon_pulse_start: Instant,
    pub nav_icon_hover_page: Option<NavPage>,
    pub nav_icon_anims: HashMap<NavPage, Instant>,
    pub page_enter_y: Tween,
    pub page_enter_alpha: Tween,
    pub page_stagger_start: Instant,
    pub startup_anim_start: Option<Instant>,
    pub title_back_squeeze: Tween,
    pub title_back_pulse: Tween,
    pub title_pane_sx: Tween,
    pub title_pane_pulse: Tween,
    pub subview_enter_x: Tween,
    pub subview_enter_alpha: Tween,
    pub refresh_btn_mix: Tween,
    pub refresh_btn_showing_action: bool,
    pub toggles: HashMap<ToggleId, ToggleAnim>,

    // Pointer state
    pub hover_action: Option<Action>,
    pub hover_tweens: HashMap<Action, Tween>,
    pub pressed_action: Option<Action>,
    pub pointer_x: f32,
    pub pointer_y: f32,
    pub mouse_pos: Option<(f32, f32)>,

    // Scroll offsets (current + smooth inertia targets)
    pub query_scroll: f32,
    pub query_scroll_target: f32,
    pub query_scroll_max: f32,
    pub watch_scroll: f32,
    pub watch_scroll_target: f32,
    pub watch_scroll_max: f32,
    pub monitor_settings_scroll: f32,
    pub monitor_settings_scroll_target: f32,
    pub monitor_settings_scroll_max: f32,
    pub push_scroll: f32,
    pub push_scroll_target: f32,
    pub push_scroll_max: f32,
    pub history_scroll: f32,
    pub history_scroll_target: f32,
    pub history_scroll_max: f32,
    pub settings_scroll: f32,
    pub settings_scroll_target: f32,
    pub settings_scroll_max: f32,
    pub accounts_overflow_scroll: f32,
    pub accounts_scroll_target: f32,
    pub accounts_scroll_max: f32,

    // Query View
    pub hotel_search_text: String,
    pub hotel_id_text: String,
    pub selected_hotel_id: String,
    pub selected_hotel_name: String,
    pub check_in: NaiveDate,
    pub check_out: NaiveDate,
    pub query_version: u64,
    pub last_room_query_at: Option<Instant>,
    pub fetching_rooms: bool,
    pub exiting_cards: bool,
    pub exit_start: Instant,
    pub exit_pending_rooms: Option<(u64, String, NaiveDate, NaiveDate, Result<Vec<HotelRoom>, String>)>,
    pub ring_opacity: Tween,
    pub ring_scale: Tween,
    pub card_enter_start: Instant,
    pub card_enter_active: bool,
    pub status_key: String,
    pub status_count: Option<usize>,
    pub status_detail: String,
    pub queried_hotel_id: String,
    pub queried_check_in: NaiveDate,
    pub queried_check_out: NaiveDate,
    pub raw_rooms: Vec<HotelRoom>,
    pub group_items: Vec<RoomGroupItem>,
    pub images: ImageCache,
    pub room_img_gen: std::sync::Arc<std::sync::atomic::AtomicU64>,
    pub room_img_anims: HashMap<usize, RoomImgAnim>,
    pub room_expand_anims: HashMap<usize, Tween>,
    pub room_pos_anims: HashMap<usize, RoomCardPosAnim>,
    pub offer_layout_cache: HashMap<(usize, u32), std::rc::Rc<CachedRoomOffers>>,
    pub last_room_cols: usize,
    pub card_rects: Vec<Rect>, // computed in query page

    // Monitoring View
    pub monitoring: bool,
    pub refreshing_monitor: bool,
    pub monitor_version: u64,
    pub next_refresh_at: Instant,
    pub consecutive_fetch_failures: u32,
    pub watched_rooms: Vec<WatchedRoomRecord>,
    pub selected_watched_idx: Option<usize>,
    pub expected_price_text: String,
    pub expected_price_anchor: Rect,
    pub expected_spin_open: bool,
    pub expected_spin_anim: PopupAnim,
    pub interval_text: String,
    pub interval_risk_anchor: Rect,
    pub chart: ChartState,
    pub pending_conversions: Vec<ConversionPromptItem>,
    pub dismissed_conversion_keys: HashSet<String>,

    // Profile & Accounts
    pub profile: Option<CtripUserProfile>,
    pub profile_loading: bool,
    pub profile_version: u64,
    pub adding_account: bool,
    pub add_account_started_at: Option<Instant>,
    pub add_account_old_sig: String,
    pub accounts_expanded: bool,
    pub accounts_expand_anim: Tween,
    pub account_row_last_y: HashMap<String, f32>,
    pub account_row_anims: HashMap<String, (Tween, Tween)>,
    pub webview_snapshot: Option<windows::Win32::Graphics::Direct2D::ID2D1Bitmap>,
    pub pending_modal_after_snapshot: Option<(ModalKind, Instant)>,
    pub cookie_sig: String,

    // Push Page
    pub gotify_url: String,
    pub gotify_token: String,
    pub gotify_token_masked: bool,
    pub gotify_status_msg: String,
    pub gotify_status_is_err: bool,
    pub gotify_test_version: u64,
    pub gotify_testing: bool,

    // History Page
    pub price_drops: Vec<PriceDropRecord>,

    // Overlays, TeachingTips & Onboarding
    pub search_popup: SearchPopupState,
    pub calendar_popup: CalendarPopupState,
    pub combo_popup: ComboPopupState,
    pub profile_flyout: ProfileFlyoutState,
    pub top_profile_anchor: Rect,
    pub nav_profile_anchor: Rect,
    pub nav_accounts_anchor: Rect,
    pub query_card_anchor: Rect,
    pub checkin_anchor: Rect,
    pub fetch_btn_anchor: Rect,
    pub monitor_tab_anchor: Rect,
    pub monitor_toggle_anchor: Rect,
    pub refresh_btn_anchor: Rect,
    pub proxy_host_anchor: Rect,
    pub teaching_tip: TeachingTipState,
    pub onboarding_active: bool,
    pub onboarding_step: i32,
    pub onboarding_pending_start: Option<Instant>,
    pub onboarding_step_delay: Option<(u8, Instant)>,
    pub modal: Option<ModalKind>,
    pub closing_modal: Option<ModalKind>,
    pub modal_anim: PopupAnim,
    pub growl: GrowlStack,

    pub monitor_wake_tx: Option<UnboundedSender<()>>,
    pub last_tick: Instant,
}

impl AppState {
    pub fn new(
        rt: tokio::runtime::Handle,
        evt_tx: Sender<AppEvent>,
        hwnd: windows::Win32::Foundation::HWND,
    ) -> Self {
        let cfg = stores::get_watched_rooms();
        let app_cfg = crate::core::settings::get();
        let today = Local::now().date_naive();
        let tomorrow = today.succ_opt().unwrap_or(today);
        let drops = stores::get_price_drops();
        let selected_watched_idx = if cfg.is_empty() { None } else { Some(0) };
        let exp_text = selected_watched_idx
            .and_then(|i| cfg.get(i))
            .filter(|r| !r.is_availability_alert && r.expected_price > 0.0)
            .map(|r| format_compact_num(r.expected_price))
            .unwrap_or_default();

        let mut st = Self {
            rt,
            evt_tx,
            hwnd,
            is_dark: crate::ui::theme::resolve_is_dark(),
            window_active: true,
            active_page: NavPage::Monitor,
            monitor_subview: MonitorSubView::Query,
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
            pane_open: true,
            pane_width: Tween::settled(220.0),
            subview_indicator: Tween::settled(0.0),
            subview_hover_q: Tween::settled(0.0),
            subview_hover_m: Tween::settled(0.0),
            subview_was_hov_q: false,
            subview_was_hov_m: false,
            nav_pill_top: Tween::settled(64.0),
            nav_pill_bottom: Tween::settled(80.0),
            nav_pill_initialized: false,
            nav_pill_in_footer: false,
            nav_icon_pulse_page: None,
            nav_icon_pulse_start: Instant::now(),
            nav_icon_hover_page: None,
            nav_icon_anims: HashMap::new(),
            page_enter_y: Tween::settled(0.0),
            page_enter_alpha: Tween::settled(1.0),
            page_stagger_start: Instant::now() - Duration::from_secs(2),
            startup_anim_start: None,
            title_back_squeeze: Tween::settled(0.0),
            title_back_pulse: Tween::settled(1.0),
            title_pane_sx: Tween::settled(1.0),
            title_pane_pulse: Tween::settled(1.0),
            subview_enter_x: Tween::settled(0.0),
            subview_enter_alpha: Tween::settled(1.0),
            refresh_btn_mix: Tween::settled(1.0),
            refresh_btn_showing_action: true,
            toggles: HashMap::new(),
            hover_action: None,
            hover_tweens: HashMap::new(),
            pressed_action: None,
            pointer_x: -1000.0,
            pointer_y: -1000.0,
            mouse_pos: None,
            query_scroll: 0.0,
            query_scroll_target: 0.0,
            query_scroll_max: 0.0,
            watch_scroll: 0.0,
            watch_scroll_target: 0.0,
            watch_scroll_max: 0.0,
            monitor_settings_scroll: 0.0,
            monitor_settings_scroll_target: 0.0,
            monitor_settings_scroll_max: 0.0,
            push_scroll: 0.0,
            push_scroll_target: 0.0,
            push_scroll_max: 0.0,
            history_scroll: 0.0,
            history_scroll_target: 0.0,
            history_scroll_max: 0.0,
            settings_scroll: 0.0,
            settings_scroll_target: 0.0,
            settings_scroll_max: 0.0,
            accounts_overflow_scroll: 0.0,
            accounts_scroll_target: 0.0,
            accounts_scroll_max: 0.0,
            hotel_search_text: String::new(),
            hotel_id_text: String::new(),
            selected_hotel_id: String::new(),
            selected_hotel_name: String::new(),
            check_in: today,
            check_out: tomorrow,
            query_version: 0,
            last_room_query_at: None,
            fetching_rooms: false,
            exiting_cards: false,
            exit_start: Instant::now(),
            exit_pending_rooms: None,
            ring_opacity: Tween::settled(0.0),
            ring_scale: Tween::settled(0.86),
            card_enter_start: Instant::now(),
            card_enter_active: false,
            status_key: "Price.EmptyState".to_string(),
            status_count: None,
            status_detail: String::new(),
            queried_hotel_id: String::new(),
            queried_check_in: today,
            queried_check_out: tomorrow,
            raw_rooms: Vec::new(),
            group_items: Vec::new(),
            images: ImageCache::new(300),
            room_img_gen: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            room_img_anims: HashMap::new(),
            room_expand_anims: HashMap::new(),
            room_pos_anims: HashMap::new(),
            offer_layout_cache: HashMap::new(),
            last_room_cols: 0,
            card_rects: Vec::new(),
            monitoring: false,
            refreshing_monitor: false,
            monitor_version: 0,
            next_refresh_at: Instant::now(),
            consecutive_fetch_failures: 0,
            watched_rooms: cfg,
            selected_watched_idx,
            expected_price_text: exp_text,
            expected_price_anchor: Rect::default(),
            expected_spin_open: false,
            expected_spin_anim: PopupAnim::default(),
            interval_text: format_compact_num(app_cfg.interval_minutes),
            interval_risk_anchor: Rect::default(),
            chart: ChartState::default(),
            pending_conversions: Vec::new(),
            dismissed_conversion_keys: HashSet::new(),
            profile: None,
            profile_loading: false,
            profile_version: 0,
            adding_account: false,
            add_account_started_at: None,
            add_account_old_sig: String::new(),
            accounts_expanded: false,
            accounts_expand_anim: Tween::settled(0.0),
            account_row_last_y: HashMap::new(),
            account_row_anims: HashMap::new(),
            webview_snapshot: None,
            pending_modal_after_snapshot: None,
            cookie_sig: String::new(),
            gotify_url: app_cfg.gotify_server_url,
            gotify_token: app_cfg.gotify_token,
            gotify_token_masked: true,
            gotify_status_msg: String::new(),
            gotify_status_is_err: false,
            gotify_test_version: 0,
            gotify_testing: false,
            price_drops: drops,
            search_popup: SearchPopupState::default(),
            calendar_popup: CalendarPopupState::default(),
            combo_popup: ComboPopupState::default(),
            profile_flyout: ProfileFlyoutState::default(),
            top_profile_anchor: Rect::default(),
            nav_profile_anchor: Rect::default(),
            nav_accounts_anchor: Rect::default(),
            query_card_anchor: Rect::default(),
            checkin_anchor: Rect::default(),
            fetch_btn_anchor: Rect::default(),
            monitor_tab_anchor: Rect::default(),
            monitor_toggle_anchor: Rect::default(),
            refresh_btn_anchor: Rect::default(),
            proxy_host_anchor: Rect::default(),
            teaching_tip: TeachingTipState::default(),
            onboarding_active: false,
            onboarding_step: -1,
            onboarding_pending_start: None,
            onboarding_step_delay: None,
            modal: None,
            closing_modal: None,
            modal_anim: PopupAnim::default(),
            growl: GrowlStack::default(),
            monitor_wake_tx: None,
            last_tick: Instant::now(),
        };
        st.sync_chart_to_selected();
        st
    }

    pub fn step_smooth_scroll(&mut self, dt_sec: f32) -> bool {
        let dt = dt_sec.clamp(0.001, 0.05);
        let factor = 1.0 - (-18.0 * dt).exp();
        let mut active = false;

        for (cur, target, max_v) in [
            (&mut self.query_scroll, &mut self.query_scroll_target, self.query_scroll_max),
            (&mut self.watch_scroll, &mut self.watch_scroll_target, self.watch_scroll_max),
            (&mut self.monitor_settings_scroll, &mut self.monitor_settings_scroll_target, self.monitor_settings_scroll_max),
            (&mut self.push_scroll, &mut self.push_scroll_target, self.push_scroll_max),
            (&mut self.history_scroll, &mut self.history_scroll_target, self.history_scroll_max),
            (&mut self.settings_scroll, &mut self.settings_scroll_target, self.settings_scroll_max),
            (&mut self.accounts_overflow_scroll, &mut self.accounts_scroll_target, self.accounts_scroll_max),
        ] {
            *target = target.clamp(0.0, max_v);
            let diff = *target - *cur;
            if diff.abs() <= 0.35 {
                *cur = *target;
            } else {
                *cur = (*cur + diff * factor).clamp(0.0, max_v);
                active = true;
            }
        }
        active
    }

    pub fn reload_watched_and_select(&mut self, select_key: Option<&str>) {
        self.watched_rooms = stores::get_watched_rooms();
        if self.watched_rooms.is_empty() {
            self.selected_watched_idx = None;
        } else if let Some(k) = select_key {
            self.selected_watched_idx = self
                .watched_rooms
                .iter()
                .position(|r| r.key == k)
                .or(Some(0));
        } else if let Some(idx) = self.selected_watched_idx {
            if idx >= self.watched_rooms.len() {
                self.selected_watched_idx = Some(self.watched_rooms.len() - 1);
            }
        } else {
            self.selected_watched_idx = Some(0);
        }

        self.expected_price_text = self
            .selected_watched()
            .filter(|r| !r.is_availability_alert && r.expected_price > 0.0)
            .map(|r| format_compact_num(r.expected_price))
            .unwrap_or_default();
        self.ensure_selected_expected_price_default();
        self.sync_chart_to_selected();
    }

    pub fn ensure_selected_expected_price_default(&mut self) {
        let Some(rec) = self.selected_watched().cloned() else {
            return;
        };
        if rec.is_availability_alert || rec.expected_price > 0.0 {
            return;
        }
        let mut cur = stores::parse_price(&rec.price);
        if cur <= 0.0 {
            if let Some(last) = rec.samples.last() {
                cur = last.price;
            }
        }
        if cur <= 0.0 {
            return;
        }
        let def = (cur - 10.0).max(0.0);
        stores::update_watched_room(&rec.key, |r| {
            if r.expected_price <= 0.0 {
                r.expected_price = def;
            }
        });
        self.watched_rooms = stores::get_watched_rooms();
        self.expected_price_text = format_compact_num(def);
    }

    pub fn selected_watched(&self) -> Option<&WatchedRoomRecord> {
        self.selected_watched_idx.and_then(|i| self.watched_rooms.get(i))
    }

    pub fn sync_chart_to_selected(&mut self) {
        if let Some(rec) = self.selected_watched().cloned() {
            self.chart.set_data(
                &rec.key,
                &rec.samples,
                rec.expected_price,
                rec.is_availability_alert,
                crate::core::settings::get().chart_animation,
            );
        } else {
            self.chart.clear();
        }
    }

    pub fn start_pane_anim(&mut self, open: bool) {
        let now = Instant::now();
        let cur = self.pane_width.value(now);
        self.pane_open = open;
        self.pane_width = Tween::new(cur, if open { 220.0 } else { 48.0 }, 0, 200, Curve::FluentEaseOut);
    }

    pub fn switch_subview(&mut self, sv: MonitorSubView, push_back: bool) {
        if self.monitor_subview == sv {
            return;
        }
        if push_back {
            self.back_stack.push(BackStep {
                page: NavPage::Monitor,
                subview: self.monitor_subview,
            });
            self.forward_stack.clear();
        }
        let now = Instant::now();
        let cur = self.subview_indicator.value(now);
        let dir = if sv == MonitorSubView::Monitoring { 140.0 } else { -140.0 };
        self.monitor_subview = sv;
        self.reset_scroll_for(NavPage::Monitor, sv);
        self.subview_indicator = Tween::new(
            cur,
            if sv == MonitorSubView::Query { 0.0 } else { 1.0 },
            0,
            240,
            Curve::FluentEaseOut,
        );
        self.subview_enter_x = Tween::new(dir, 0.0, 0, 280, Curve::FluentEaseOut);
        self.subview_enter_alpha = Tween::new(0.0, 1.0, 0, 180, Curve::FluentEaseOut);
        self.page_stagger_start = now;
        self.close_popups();
    }

    pub fn reset_scroll_for(&mut self, page: NavPage, subview: MonitorSubView) {
        match page {
            NavPage::Monitor => match subview {
                MonitorSubView::Query => {
                    self.query_scroll = 0.0;
                    self.query_scroll_target = 0.0;
                }
                MonitorSubView::Monitoring => {
                    self.watch_scroll = 0.0;
                    self.watch_scroll_target = 0.0;
                    self.monitor_settings_scroll = 0.0;
                    self.monitor_settings_scroll_target = 0.0;
                }
            },
            NavPage::Accounts => {
                self.accounts_overflow_scroll = 0.0;
                self.accounts_scroll_target = 0.0;
            }
            NavPage::Push => {
                self.push_scroll = 0.0;
                self.push_scroll_target = 0.0;
            }
            NavPage::History => {
                self.history_scroll = 0.0;
                self.history_scroll_target = 0.0;
            }
            NavPage::Settings => {
                self.settings_scroll = 0.0;
                self.settings_scroll_target = 0.0;
            }
        }
    }

    pub fn navigate_to(&mut self, page: NavPage, push_back: bool) {
        if self.active_page == page {
            self.reset_scroll_for(page, self.monitor_subview);
            return;
        }
        if push_back {
            self.back_stack.push(BackStep {
                page: self.active_page,
                subview: self.monitor_subview,
            });
            self.forward_stack.clear();
        }
        let now = Instant::now();
        self.active_page = page;
        self.reset_scroll_for(page, self.monitor_subview);
        self.nav_icon_pulse_page = Some(page);
        self.nav_icon_pulse_start = now;
        self.nav_icon_anims.insert(page, now);
        self.page_stagger_start = now;
        if page != NavPage::Accounts {
            self.webview_snapshot = None;
            self.account_row_last_y.clear();
            self.account_row_anims.clear();
        }
        if page == NavPage::Monitor {
            self.page_enter_y = Tween::new(28.0, 0.0, 0, 250, Curve::FluentEaseOut);
            self.page_enter_alpha = Tween::new(0.0, 1.0, 0, 167, Curve::FluentEaseOut);
        } else {
            // Settings/Push/Accounts/History cascade individual cards via stagger_entrance while title stays anchored
            self.page_enter_y = Tween::settled(0.0);
            self.page_enter_alpha = Tween::settled(1.0);
        }
        self.close_popups();
    }

    pub fn show_modal(&mut self, modal: ModalKind) {
        let now = Instant::now();
        self.closing_modal = None;
        self.modal = Some(modal);
        self.modal_anim.open_now(now);
        self.close_popups();
    }

    pub fn take_and_close_modal(&mut self) -> Option<ModalKind> {
        let m = self.modal.take()?;
        let now = Instant::now();
        self.closing_modal = Some(m.clone());
        self.modal_anim.close_now(now);
        Some(m)
    }

    pub fn toggle_anim_values(&mut self, id: ToggleId, on: bool, hovered: bool, now: Instant) -> (f32, f32) {
        let entry = self.toggles.entry(id).or_insert_with(|| ToggleAnim {
            on,
            knob_pos: Tween::settled(if on { 1.0 } else { 0.0 }),
            hover_t: Tween::settled(if hovered { 1.0 } else { 0.0 }),
            was_hovered: hovered,
        });
        if entry.on != on {
            let cur = entry.knob_pos.value(now);
            entry.on = on;
            entry.knob_pos = Tween::new(cur, if on { 1.0 } else { 0.0 }, 0, 170, Curve::FluentEaseOut);
        }
        if entry.was_hovered != hovered {
            let cur = entry.hover_t.value(now);
            entry.was_hovered = hovered;
            entry.hover_t = Tween::new(cur, if hovered { 1.0 } else { 0.0 }, 0, 120, Curve::FluentEaseOut);
        }
        (entry.knob_pos.value(now), entry.hover_t.value(now))
    }

    pub fn any_toggle_animating(&self, now: Instant) -> bool {
        self.toggles
            .values()
            .any(|t| t.knob_pos.is_active(now) || t.hover_t.is_active(now))
    }

    pub fn any_nav_icon_animating(&self, now: Instant) -> bool {
        self.nav_icon_anims
            .values()
            .any(|t0| now.saturating_duration_since(*t0).as_secs_f32() * 1000.0 < 380.0)
    }

    pub fn any_room_card_animating(&self, now: Instant) -> bool {
        self.room_img_anims
            .values()
            .any(|a| a.slide.is_active(now) || a.btn_alpha.is_active(now))
            || self.room_expand_anims.values().any(|t| t.is_active(now))
            || self
                .room_pos_anims
                .values()
                .any(|p| p.x.is_active(now) || p.y.is_active(now) || p.w.is_active(now) || p.hover_dy.is_active(now))
    }

    pub fn set_hover_action(&mut self, next: Option<Action>, now: Instant) {
        if self.hover_action == next {
            return;
        }
        if let Some(prev) = self.hover_action.take() {
            if prev != Action::Noop {
                let cur = self.hover_tweens.get(&prev).map(|t| t.value(now)).unwrap_or(1.0);
                self.hover_tweens
                    .insert(prev, Tween::new(cur, 0.0, 0, 120, Curve::EaseInOut));
            }
        }
        if let Some(ref act) = next {
            if *act != Action::Noop {
                let cur = self.hover_tweens.get(act).map(|t| t.value(now)).unwrap_or(0.0);
                self.hover_tweens
                    .insert(act.clone(), Tween::new(cur, 1.0, 0, 120, Curve::EaseInOut));
            }
        }
        self.hover_action = next;
    }

    pub fn prune_settled_hover_tweens(&mut self, now: Instant) {
        self.hover_tweens.retain(|act, tw| {
            tw.is_active(now) || (tw.to > 0.5 && self.hover_action.as_ref() == Some(act))
        });
    }

    pub fn any_hover_animating(&self, now: Instant) -> bool {
        self.hover_tweens.values().any(|t| t.is_active(now))
    }

    pub fn any_account_row_animating(&self, now: Instant) -> bool {
        self.account_row_anims
            .values()
            .any(|(dy, al)| dy.is_active(now) || al.is_active(now))
    }

    pub fn startup_stagger_h(&self, now: Instant, step: usize) -> (f32, f32) {
        let Some(start) = self.startup_anim_start else {
            return (0.0, 1.0);
        };
        let delay = (step.min(6) as f32) * 0.036;
        let elapsed = now.saturating_duration_since(start).as_secs_f32() - delay;
        if elapsed <= 0.0 {
            return (-14.0, 0.0);
        }
        let tp = (elapsed / 0.28).clamp(0.0, 1.0);
        let op = (elapsed / 0.22).clamp(0.0, 1.0);
        let dx = -14.0 * (1.0 - crate::ui::anim::eval_curve(tp, Curve::FluentEaseOut));
        let alpha = crate::ui::anim::eval_curve(op, Curve::EaseInOut);
        (dx, alpha)
    }

    pub fn any_startup_animating(&self, now: Instant) -> bool {
        self.startup_anim_start
            .is_some_and(|t0| now.saturating_duration_since(t0) < Duration::from_millis(650))
    }

    pub fn startup_stagger_v(&self, now: Instant, step: usize) -> (f32, f32) {
        let Some(start) = self.startup_anim_start else {
            return (0.0, 1.0);
        };
        let total = Duration::from_millis(650);
        if now.saturating_duration_since(start) >= total {
            return (0.0, 1.0);
        }
        crate::ui::anim::stagger_entrance(now, start, step)
    }

    pub fn set_expected_spin_open(&mut self, open: bool) {
        if self.expected_spin_open == open {
            return;
        }
        self.expected_spin_open = open;
        let now = Instant::now();
        if open {
            self.expected_spin_anim.open_now(now);
        } else {
            self.expected_spin_anim.close_now(now);
        }
    }

    pub fn close_popups(&mut self) {
        self.search_popup.set_mode(SearchDropMode::Hidden, 56.0);
        self.calendar_popup.set_open(false);
        self.combo_popup.set_open(None);
        self.profile_flyout.set_open(false);
        if matches!(
            self.teaching_tip.active,
            Some(
                TeachingTipKind::IntervalRisk
                    | TeachingTipKind::LoginPrompt
                    | TeachingTipKind::ProxyIncomplete
                    | TeachingTipKind::QueryRateLimit
            )
        ) {
            self.teaching_tip.close();
        }
        self.set_expected_spin_open(false);
    }

    pub fn has_blocking_overlay(&self) -> bool {
        self.modal.is_some() || self.profile_flyout.open || self.combo_popup.open.is_some()
    }

    pub fn open_proxy_editor(&mut self) {
        let cfg = stores::get_proxy_config();
        let selected = if cfg.nodes.is_empty() { None } else { Some(0) };
        let mut pe = ProxyEditorState {
            nodes: cfg.nodes,
            selected,
            draft_name: String::new(),
            draft_scheme: ProxyScheme::Http,
            draft_host: String::new(),
            draft_port: String::new(),
            draft_user: String::new(),
            draft_pass: String::new(),
            pass_masked: true,
            status_msg: String::new(),
            status_is_err: false,
        };
        pe.load_selected_into_draft();
        self.show_modal(ModalKind::ProxyEditor(pe));
    }

    pub fn refresh_status_text(&self) -> String {
        let mut s = match self.status_count {
            Some(c) => crate::core::i18n::fmt(&self.status_key, &[&c.to_string()]),
            None => crate::core::i18n::get(&self.status_key).to_string(),
        };
        if !self.status_detail.is_empty() {
            s.push(' ');
            s.push_str(&self.status_detail);
        }
        s
    }
}

impl ProxyEditorState {
    pub fn load_selected_into_draft(&mut self) {
        if let Some(n) = self.selected.and_then(|i| self.nodes.get(i)) {
            self.draft_name = n.name.clone();
            self.draft_scheme = n.scheme;
            self.draft_host = n.host.clone();
            self.draft_port = if n.port > 0 { n.port.to_string() } else { String::new() };
            self.draft_user = n.username.clone();
            self.draft_pass = n.password();
        } else {
            self.draft_name.clear();
            self.draft_scheme = ProxyScheme::Http;
            self.draft_host.clear();
            self.draft_port.clear();
            self.draft_user.clear();
            self.draft_pass.clear();
        }
        self.status_msg.clear();
        self.status_is_err = false;
    }

    pub fn commit_draft_to_selected(&mut self) -> Result<(), &'static str> {
        let mut node = ProxyNode {
            name: self.draft_name.trim().to_string(),
            scheme: self.draft_scheme,
            host: ProxyNode::normalize_host(&self.draft_host),
            port: self.draft_port.trim().parse::<u16>().unwrap_or(0),
            username: self.draft_user.trim().to_string(),
            password_protected: String::new(),
        };
        if let Some(err_key) = node.validate(Some(&self.draft_port), !self.draft_pass.is_empty()) {
            return Err(err_key);
        }
        node.set_password(&self.draft_pass);
        if let Some(idx) = self.selected {
            let dup = self
                .nodes
                .iter()
                .enumerate()
                .any(|(i, other)| i != idx && other.key() == node.key());
            if dup {
                return Err("ProxyDialog.DuplicateBody");
            }
            if idx < self.nodes.len() {
                self.nodes[idx] = node;
            }
        } else {
            if self.nodes.iter().any(|other| other.key() == node.key()) {
                return Err("ProxyDialog.DuplicateBody");
            }
            self.nodes.push(node);
            self.selected = Some(self.nodes.len() - 1);
        }
        Ok(())
    }
}

pub fn format_compact_num(v: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    if (v - v.round()).abs() < 0.005 {
        format!("{}", v.round() as i64)
    } else {
        let s = format!("{v:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}
