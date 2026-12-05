//! Per-[`Field`] metadata: widget kind, animation-flag mapping, display label, secrecy.

use crate::config::AnimationsConfig;
use crate::t;

use super::{Field, FieldKind, freq_label};

impl Field {
    pub fn kind(self) -> FieldKind {
        match self {
            Field::Atlas(field) => field.kind(),
            Field::CookiesFile
            | Field::DownloadDir
            | Field::LocalMusicRoot
            | Field::AudioMpvOutput
            | Field::AudioMpvDevice
            | Field::AudioMpvCacheForward
            | Field::AudioMpvCacheBack
            | Field::AudiusAppName
            | Field::JamendoClientId
            | Field::ApiKey
            | Field::ListenBrainzToken
            | Field::SpotifyClientId
            | Field::SpotifyRedirectPort
            | Field::ThemeColor(_) => FieldKind::Text,
            Field::BeginnerMode
            | Field::Mouse
            | Field::AlbumArt
            | Field::LocalIncludeDownloadDir
            | Field::LocalMusicRootRecursive
            | Field::AutoplayOnStart
            | Field::EnqueueNext
            | Field::SearchYoutube
            | Field::SearchSoundCloud
            | Field::SearchAudius
            | Field::SearchJamendo
            | Field::SearchInternetArchive
            | Field::SearchRadioBrowser
            | Field::BigText
            | Field::MouseWheelVolume
            | Field::Gapless
            | Field::MediaControls
            | Field::AutoContinueVideos
            | Field::SkipNonMusic
            | Field::UpdateCheck
            | Field::AutoplayStreaming
            | Field::Normalize
            | Field::AiEnabled
            | Field::RomanizedTitles
            | Field::RetroMode
            | Field::BackgroundNone
            | Field::AnimPauseUnfocused
            | Field::AnimMaster
            | Field::AnimTitle
            | Field::AnimHeart
            | Field::AnimSeekbar
            | Field::AnimSpinner
            | Field::AnimEqBars
            | Field::AnimControls
            | Field::AnimBorder
            | Field::AnimTrackIntro
            | Field::AnimLyrics
            | Field::AnimToast
            | Field::AnimVolumeFlash
            | Field::AnimLikeBurst
            | Field::AnimSeekFlash
            | Field::AnimSelection
            | Field::AnimStagger
            | Field::AnimCaret
            | Field::AnimTabs
            | Field::AnimPopupFade
            | Field::AnimActivity
            | Field::AnimAboutFx
            | Field::AnimPauseFlash
            | Field::AnimErrorShake
            | Field::AnimTimeGlow
            | Field::AnimProgressSparkle
            | Field::AnimBorderChase
            | Field::AnimRain
            | Field::AnimDonut
            | Field::AnimVisualizer
            | Field::AnimStarfield
            | Field::AnimBounce
            | Field::AnimComets
            | Field::AnimSnow
            | Field::AnimFireflies
            | Field::AnimCube
            | Field::AnimAquarium
            | Field::AnimWaves
            | Field::AnimFireworks
            | Field::AnimLife
            | Field::AnimPipes
            | Field::AnimPlasma
            | Field::LastfmEnabled
            | Field::LastfmLoveSync
            | Field::ListenBrainzEnabled
            | Field::ScrobbleLocalFiles => FieldKind::Toggle,
            Field::Language
            | Field::SearchSource
            | Field::StreamingSource
            | Field::EqPreset
            | Field::GeminiModel
            | Field::ThemePreset
            | Field::CuratingMode
            | Field::DjGemLanguage
            | Field::AudioBackend
            | Field::LongFormSeekOptimization
            | Field::VideoLayout
            | Field::AlbumArtQuality
            | Field::PlayerBarPosition
            | Field::SpotifyImportMode
            | Field::StreamingMode => FieldKind::Select,
            Field::Speed
            | Field::SeekInterval
            | Field::LocalCrossfade
            | Field::Band(_)
            | Field::AnimFps => FieldKind::Slider,
            Field::ExportPersonalData
            | Field::ResetKeybindings
            | Field::ResetAll
            | Field::ClearRomanizedTitleCache
            | Field::RadioRecording
            | Field::AudioOutput
            | Field::LastfmConnect
            | Field::SpotifyConnect
            | Field::SpotifyImport => FieldKind::Button,
        }
    }

    /// For an animation toggle field, a mutable handle to its flag inside an
    /// [`AnimationsConfig`]; `None` for any non-animation field. This single mapping is the
    /// source of truth used for both rendering the checkbox and flipping it on input — so the
    /// 41 toggles (master + 40 effects) never drift out of sync across the display / toggle /
    /// persist paths.
    pub(crate) fn anim_flag(self, a: &mut AnimationsConfig) -> Option<&mut bool> {
        Some(match self {
            Field::AnimMaster => &mut a.master,
            Field::AnimTitle => &mut a.title,
            Field::AnimHeart => &mut a.heart,
            Field::AnimSeekbar => &mut a.seekbar,
            Field::AnimSpinner => &mut a.spinner,
            Field::AnimEqBars => &mut a.eq_bars,
            Field::AnimControls => &mut a.controls,
            Field::AnimBorder => &mut a.border,
            Field::AnimTrackIntro => &mut a.track_intro,
            Field::AnimLyrics => &mut a.lyrics,
            Field::AnimToast => &mut a.toast,
            Field::AnimVolumeFlash => &mut a.volume_flash,
            Field::AnimLikeBurst => &mut a.like_burst,
            Field::AnimSeekFlash => &mut a.seek_flash,
            Field::AnimSelection => &mut a.selection,
            Field::AnimStagger => &mut a.stagger,
            Field::AnimCaret => &mut a.caret,
            Field::AnimTabs => &mut a.tabs,
            Field::AnimPopupFade => &mut a.popup_fade,
            Field::AnimActivity => &mut a.activity,
            Field::AnimAboutFx => &mut a.about_fx,
            Field::AnimPauseFlash => &mut a.pause_flash,
            Field::AnimErrorShake => &mut a.error_shake,
            Field::AnimTimeGlow => &mut a.time_glow,
            Field::AnimProgressSparkle => &mut a.progress_sparkle,
            Field::AnimBorderChase => &mut a.border_chase,
            Field::AnimRain => &mut a.rain,
            Field::AnimDonut => &mut a.donut,
            Field::AnimVisualizer => &mut a.visualizer,
            Field::AnimStarfield => &mut a.starfield,
            Field::AnimBounce => &mut a.bounce,
            Field::AnimComets => &mut a.comets,
            Field::AnimSnow => &mut a.snow,
            Field::AnimFireflies => &mut a.fireflies,
            Field::AnimCube => &mut a.cube,
            Field::AnimAquarium => &mut a.aquarium,
            Field::AnimWaves => &mut a.waves,
            Field::AnimFireworks => &mut a.fireworks,
            Field::AnimLife => &mut a.life,
            Field::AnimPipes => &mut a.pipes,
            Field::AnimPlasma => &mut a.plasma,
            _ => return None,
        })
    }

    pub fn label_cow(self) -> std::borrow::Cow<'static, str> {
        use std::borrow::Cow;
        match self {
            Field::Band(i) => Cow::Owned(format!("{:>5}", freq_label(i))),
            other => Cow::Borrowed(match other {
                Field::Atlas(field) => field.label_str(),
                Field::BeginnerMode => t!("Beginner Mode", "비기너 모드", "ビギナーモード"),
                Field::Language => t!("Language", "언어", "言語"),
                Field::SearchSource => t!("Search source", "검색 소스", "検索ソース"),
                Field::StreamingSource => t!("Streaming source", "추천 소스", "おすすめソース"),
                Field::SearchYoutube => t!("YouTube", "YouTube", "YouTube"),
                Field::SearchSoundCloud => t!("SoundCloud", "SoundCloud", "SoundCloud"),
                Field::SearchAudius => t!("Audius", "Audius", "Audius"),
                Field::AudiusAppName => t!("Audius app name", "Audius 앱 이름", "Audiusアプリ名"),
                Field::SearchJamendo => t!("Jamendo", "Jamendo", "Jamendo"),
                Field::JamendoClientId => t!(
                    "Jamendo client_id",
                    "Jamendo client_id",
                    "Jamendo client_id"
                ),
                Field::SearchInternetArchive => {
                    t!("Internet Archive", "Internet Archive", "Internet Archive")
                }
                Field::SearchRadioBrowser => {
                    t!("Radio Browser", "Radio Browser", "Radio Browser")
                }
                Field::CookiesFile => t!("Cookies file", "쿠키 파일", "Cookieファイル"),
                Field::DownloadDir => t!("Download dir", "다운로드 폴더", "ダウンロード先"),
                Field::LocalIncludeDownloadDir => t!(
                    "Include downloads",
                    "다운로드 폴더 포함",
                    "ダウンロードを含む"
                ),
                Field::LocalMusicRoot => t!("Music folder", "음악 폴더", "音楽フォルダー"),
                Field::LocalMusicRootRecursive => {
                    t!("Scan subfolders", "하위 폴더 스캔", "サブフォルダーを含む")
                }
                Field::Mouse => t!(
                    "Mouse (next launch)",
                    "마우스 (재시작 후 적용)",
                    "マウス (次回起動時)"
                ),
                Field::AlbumArt => t!("Album art", "앨범 아트", "アルバムアート"),
                Field::AlbumArtQuality => {
                    t!("Album art quality", "앨범 아트 화질", "アルバムアート画質")
                }
                Field::PlayerBarPosition => t!(
                    "Player bar position",
                    "플레이어 바 위치",
                    "プレイヤーバー位置"
                ),
                Field::AutoplayOnStart => t!(
                    "Autoplay on launch",
                    "앱 시작 시 자동재생",
                    "起動時に自動再生"
                ),
                Field::EnqueueNext => {
                    t!("Enqueue as next", "큐 추가: 다음 곡", "キュー追加: 次の曲")
                }
                Field::UpdateCheck => {
                    t!("Check for updates", "업데이트 확인", "アップデート確認")
                }
                Field::ExportPersonalData => t!(
                    "Export personal data",
                    "개인 데이터 내보내기",
                    "個人データのエクスポート"
                ),
                Field::ResetKeybindings => {
                    t!("Reset keybindings", "단축키 초기화", "ショートカット初期化")
                }
                Field::ResetAll => t!(
                    "Reset all settings",
                    "모든 설정 초기화",
                    "すべての設定を初期化"
                ),
                Field::BigText => t!("Large text", "큰 글자 모드", "大きな文字モード"),
                Field::Speed => t!("Playback speed", "재생 속도", "再生速度"),
                Field::SeekInterval => t!("Seek interval", "탐색 간격", "シーク間隔"),
                Field::LocalCrossfade => t!(
                    "Local crossfade",
                    "로컬 크로스페이드",
                    "ローカルクロスフェード"
                ),
                Field::MouseWheelVolume => {
                    t!("Wheel volume", "휠 볼륨 조절", "ホイール音量調節")
                }
                Field::Gapless => t!(
                    "Gapless (next launch)",
                    "갭리스 (재시작 후 적용)",
                    "ギャップレス (次回起動時)"
                ),
                Field::MediaControls => t!(
                    "OS media controls",
                    "OS 미디어 컨트롤",
                    "OSメディアコントロール"
                ),
                Field::SkipNonMusic => t!(
                    "Skip non-music segments",
                    "음악이 아닌 구간 건너뛰기",
                    "音楽以外の区間をスキップ"
                ),
                Field::AutoContinueVideos => t!(
                    "Auto-continue videos",
                    "영상 자동 이어재생",
                    "動画の自動連続再生"
                ),
                Field::VideoLayout => t!("Video window", "영상 창", "動画ウィンドウ"),
                Field::RadioRecording => t!("Radio recording", "라디오 녹음", "ラジオ録音"),
                Field::AudioBackend => {
                    t!("Backend (mpv)", "백엔드 (mpv)", "バックエンド (mpv)")
                }
                Field::AudioOutput => t!("Audio output", "오디오 출력", "オーディオ出力"),
                Field::AudioMpvOutput => t!(
                    "mpv output (next launch)",
                    "mpv 출력 (재시작 후 적용)",
                    "mpv出力 (次回起動時)"
                ),
                Field::AudioMpvDevice => t!(
                    "mpv device (next launch)",
                    "mpv 장치 (재시작 후 적용)",
                    "mpvデバイス (次回起動時)"
                ),
                Field::LongFormSeekOptimization => {
                    t!("Long-form seek", "긴 미디어 탐색", "長尺メディアのシーク")
                }
                Field::AudioMpvCacheForward => t!(
                    "Cache forward (next launch)",
                    "앞쪽 캐시 (재시작 후 적용)",
                    "前方キャッシュ (次回起動時)"
                ),
                Field::AudioMpvCacheBack => t!(
                    "Cache back (next launch)",
                    "뒤쪽 캐시 (재시작 후 적용)",
                    "後方キャッシュ (次回起動時)"
                ),
                Field::AutoplayStreaming => t!("Autoplay", "자동재생", "自動再生"),
                Field::CuratingMode => {
                    t!("Curating mode", "큐레이팅 방식", "キュレーション方式")
                }
                Field::StreamingMode => t!(
                    "Curating style",
                    "큐레이팅 스타일",
                    "キュレーションスタイル"
                ),
                Field::EqPreset => t!("Preset", "프리셋", "プリセット"),
                Field::Band(_) => unreachable!("handled above"),
                Field::Normalize => {
                    t!("Normalize (loudness)", "음량 평준화", "音量の正規化")
                }
                Field::AiEnabled => t!("DJ Gem chat", "DJ Gem 채팅", "DJ Gemチャット"),
                Field::GeminiModel => t!("Model", "모델", "モデル"),
                Field::ApiKey => t!("API key", "API 키", "APIキー"),
                Field::DjGemLanguage => t!("Reply language", "답변 언어", "応答言語"),
                Field::RomanizedTitles => t!(
                    "Romanized titles",
                    "제목 로마자 표기",
                    "タイトルのローマ字表記"
                ),
                Field::ClearRomanizedTitleCache => t!(
                    "Clear romanized title cache",
                    "로마자 제목 캐시 삭제",
                    "ローマ字キャッシュ削除"
                ),
                Field::RetroMode => t!("Retro mode", "레트로 모드", "レトロモード"),
                Field::ThemePreset => t!("Preset", "프리셋", "プリセット"),
                Field::BackgroundNone => t!("Background: None", "배경 없음", "背景なし"),
                Field::ThemeColor(role) => role.label(),
                Field::AnimMaster => t!(
                    "Enable animations",
                    "애니메이션 켜기",
                    "アニメーション有効化"
                ),
                Field::AnimFps => t!("Frame rate", "프레임 레이트", "フレームレート"),
                Field::AnimPauseUnfocused => t!(
                    "Pause when unfocused",
                    "포커스 없을 때 정지",
                    "非フォーカス時に停止"
                ),
                Field::AnimTitle => t!("Title shimmer", "제목 반짝임", "タイトルの輝き"),
                Field::AnimHeart => t!("Beating heart", "하트 박동", "ハートの鼓動"),
                Field::AnimSeekbar => {
                    t!("Seekbar glow", "탐색바 반짝임", "シークバーの輝き")
                }
                Field::AnimSpinner => {
                    t!("Now-playing spinner", "재생 스피너", "再生スピナー")
                }
                Field::AnimEqBars => t!("EQ bars", "EQ 막대", "EQバー"),
                Field::AnimControls => {
                    t!("Control pulse", "컨트롤 펄스", "コントロールパルス")
                }
                Field::AnimBorder => t!("Breathing border", "테두리 호흡", "枠線の呼吸"),
                Field::AnimTrackIntro => t!(
                    "Track intro reveal",
                    "곡 시작 타이틀 등장",
                    "曲開始のタイトル登場"
                ),
                Field::AnimLyrics => t!("Lyrics glow", "가사 글로우", "歌詞グロー"),
                Field::AnimToast => t!(
                    "Status typewriter",
                    "상태 메시지 타자기",
                    "状態のタイプライター"
                ),
                Field::AnimVolumeFlash => {
                    t!("Volume flash", "볼륨 플래시", "音量フラッシュ")
                }
                Field::AnimLikeBurst => {
                    t!("Like heart burst", "좋아요 하트 팡", "高評価ハートバースト")
                }
                Field::AnimSeekFlash => t!("Seek ripple", "탐색 물결", "シークの波紋"),
                Field::AnimSelection => {
                    t!("Selection breathing", "선택 줄 숨쉬기", "選択行の呼吸")
                }
                Field::AnimStagger => {
                    t!("List cascade", "목록 캐스케이드", "リストカスケード")
                }
                Field::AnimCaret => t!("Caret blink", "커서 깜빡임", "カーソル点滅"),
                Field::AnimTabs => t!("Tab pop", "탭 강조 팝", "タブのポップ"),
                Field::AnimPopupFade => {
                    t!("Popup fade-in", "팝업 페이드인", "ポップアップフェード")
                }
                Field::AnimActivity => t!("Activity dots", "진행 표시 점", "進行表示ドット"),
                Field::AnimAboutFx => {
                    t!("About sparkles", "정보 카드 반짝임", "情報カードの輝き")
                }
                Field::AnimPauseFlash => {
                    t!("Pause light wave", "일시정지 파장", "一時停止の波")
                }
                Field::AnimErrorShake => t!("Error shake", "오류 흔들림", "エラーの揺れ"),
                Field::AnimTimeGlow => t!("Second-tick glow", "초침 글로우", "秒針グロー"),
                Field::AnimProgressSparkle => {
                    t!("Playhead sparkles", "재생 지점 불꽃", "再生位置の火花")
                }
                Field::AnimBorderChase => t!("Border comet", "테두리 혜성", "枠線の彗星"),
                Field::AnimRain => t!("Matrix rain", "매트릭스 비", "マトリックスの雨"),
                Field::AnimDonut => t!("Spinning donut", "회전 도넛", "回転ドーナツ"),
                Field::AnimVisualizer => {
                    t!("Visualizer", "비주얼라이저", "ビジュアライザー")
                }
                Field::AnimStarfield => t!("Starfield / notes", "별·음표", "星·音符"),
                Field::AnimBounce => t!("Bouncing logo", "튕기는 로고", "跳ねるロゴ"),
                Field::AnimComets => t!("Shooting stars", "별똥별", "流れ星"),
                Field::AnimSnow => t!("Snowfall", "눈 내림", "降雪"),
                Field::AnimFireflies => t!("Fireflies", "반딧불", "ホタル"),
                Field::AnimCube => t!(
                    "Wireframe cube",
                    "와이어프레임 큐브",
                    "ワイヤーフレームキューブ"
                ),
                Field::AnimAquarium => t!("Aquarium", "수족관", "アクアリウム"),
                Field::AnimWaves => t!("Ocean waves", "파도", "海の波"),
                Field::AnimFireworks => t!("Fireworks", "불꽃놀이", "花火"),
                Field::AnimLife => t!("Game of Life", "생명 게임", "ライフゲーム"),
                Field::AnimPipes => t!("Pipes", "파이프", "パイプ"),
                Field::AnimPlasma => t!("Plasma field", "플라즈마", "プラズマ"),
                Field::LastfmEnabled => t!(
                    "Scrobble to Last.fm",
                    "Last.fm 스크로블",
                    "Last.fmスクロブル"
                ),
                Field::LastfmConnect => {
                    t!("Last.fm account", "Last.fm 계정", "Last.fmアカウント")
                }
                Field::LastfmLoveSync => t!(
                    "Sync likes as loves",
                    "좋아요를 love로 동기화",
                    "高評価をloveと同期"
                ),
                Field::ListenBrainzEnabled => t!(
                    "Scrobble to ListenBrainz",
                    "ListenBrainz 스크로블",
                    "ListenBrainzスクロブル"
                ),
                Field::ListenBrainzToken => {
                    t!("User token", "사용자 토큰", "ユーザートークン")
                }
                Field::ScrobbleLocalFiles => t!(
                    "Scrobble local files",
                    "로컬 파일 스크로블",
                    "ローカル曲のスクロブル"
                ),
                Field::SpotifyClientId => t!("Client ID", "클라이언트 ID", "クライアントID"),
                Field::SpotifyRedirectPort => {
                    t!("Redirect port", "리다이렉트 포트", "リダイレクトポート")
                }
                Field::SpotifyConnect => {
                    t!("Spotify account", "Spotify 계정", "Spotifyアカウント")
                }
                Field::SpotifyImportMode => t!(
                    "Spotify import mode",
                    "Spotify 가져오기 모드",
                    "Spotifyインポートモード"
                ),
                Field::SpotifyImport => t!(
                    "Import from Spotify…",
                    "Spotify에서 가져오기…",
                    "Spotifyからインポート…"
                ),
            }),
        }
    }

    pub fn label(self) -> String {
        self.label_cow().into_owned()
    }

    /// Whether the field's value must be hidden when displayed (keys / tokens).
    pub fn is_secret(self) -> bool {
        matches!(self, Field::ApiKey | Field::ListenBrainzToken)
    }
}
