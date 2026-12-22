"use strict";

// Keep wire payloads, provider IDs and media titles untranslated. Strings not
// yet in a locale stay in their original English rather than guessing.
const ReelI18n = (() => {
  const languages = ["es", "fr", "vi"];
  const entries = {
    "TMDB API key": ["Clave API de TMDB", "Clé API TMDB", "Khóa API TMDB"],
    "OMDb API key": ["Clave API de OMDb", "Clé API OMDb", "Khóa API OMDb"],
    "Download Verified Package": ["Descargar paquete verificado", "Télécharger le paquet vérifié", "Tải gói đã xác minh"],
    "Install and Relaunch": ["Instalar y reiniciar", "Installer et relancer", "Cài đặt và mở lại"],
    "Trakt sign-in expired. Start again in Settings.": ["Inicio de sesión de Trakt caducado. Vuelve a intentarlo en Configuración.", "Connexion Trakt expirée. Réessayez dans les paramètres.", "Phiên đăng nhập Trakt đã hết hạn. Hãy thử lại trong Cài đặt."],
    "Trakt sign-in was denied. Start again in Settings.": ["Inicio de sesión de Trakt rechazado. Vuelve a intentarlo en Configuración.", "Connexion Trakt refusée. Réessayez dans les paramètres.", "Đăng nhập Trakt đã bị từ chối. Hãy thử lại trong Cài đặt."],
    "Trakt sign-in stopped. Start again in Settings.": ["Inicio de sesión de Trakt detenido. Vuelve a intentarlo en Configuración.", "Connexion Trakt interrompue. Réessayez dans les paramètres.", "Đăng nhập Trakt đã dừng. Hãy thử lại trong Cài đặt."],
    "Trakt authorization expired. Sign in again.": ["Autorización de Trakt caducada. Inicia sesión de nuevo.", "Autorisation Trakt expirée. Reconnectez-vous.", "Quyền truy cập Trakt đã hết hạn. Vui lòng đăng nhập lại."],
    "Could not open the Trakt activation page. Scan the QR code instead.": ["No se pudo abrir la página de activación de Trakt. Escanea el código QR.", "Impossible d’ouvrir la page d’activation de Trakt. Scannez le code QR.", "Không mở được trang kích hoạt Trakt. Hãy quét mã QR."],
    "Start QR sign-in first.": ["Inicia primero la sesión con código QR.", "Lancez d’abord la connexion par QR code.", "Hãy bắt đầu đăng nhập bằng mã QR trước."],
    "Could not connect to Discord.": ["No se pudo conectar a Discord.", "Impossible de se connecter à Discord.", "Không kết nối được Discord."],
    "Could not reach Trakt.": ["No se pudo contactar con Trakt.", "Impossible de joindre Trakt.", "Không thể kết nối với Trakt."],
    "Trakt did not return a valid response.": ["Trakt no devolvió una respuesta válida.", "Trakt n’a pas renvoyé de réponse valide.", "Trakt không trả về phản hồi hợp lệ."],
    "1 hour": ["1 hora", "1 heure", "1 giờ"],
    "30 minutes": ["30 minutos", "30 minutes", "30 phút"],
    "Advanced": ["Avanzado", "Avancé", "Nâng cao"],
    "Advanced connection": ["Conexión avanzada", "Connexion avancée", "Kết nối nâng cao"],
    "Advanced network setup": ["Configuración de red avanzada", "Configuration réseau avancée", "Cài đặt mạng nâng cao"],
    "Any device": ["Cualquier dispositivo", "Tous les appareils", "Bất kỳ thiết bị nào"],
    "Appearance": ["Apariencia", "Apparence", "Giao diện"],
    "Artwork and Ratings": ["Imágenes y valoraciones", "Illustrations et notes", "Hình ảnh và điểm đánh giá"],
    "Automatic": ["Automático", "Automatique", "Tự động"],
    "Back": ["Atrás", "Retour", "Quay lại"],
    "Cancel": ["Cancelar", "Annuler", "Hủy"],
    "Check Discord": ["Comprobar Discord", "Vérifier Discord", "Kiểm tra Discord"],
    "Check for Updates": ["Buscar actualizaciones", "Rechercher les mises à jour", "Kiểm tra bản cập nhật"],
    "Checking": ["Comprobando", "Vérification", "Đang kiểm tra"],
    "Checking…": ["Comprobando…", "Vérification…", "Đang kiểm tra…"],
    "Checking playback…": ["Comprobando reproducción…", "Vérification de la lecture…", "Đang kiểm tra nội dung đang phát…"],
    "Checking Discord…": ["Comprobando Discord…", "Vérification de Discord…", "Đang kiểm tra Discord…"],
    "Choose Playback Source": ["Elegir fuente de reproducción", "Choisir la source de lecture", "Chọn nguồn phát"],
    "Choose a playback device": ["Elegir dispositivo", "Choisir un appareil", "Chọn thiết bị phát"],
    "Client ID": ["ID de cliente", "ID client", "ID ứng dụng"],
    "Connect": ["Conectar", "Connecter", "Kết nối"],
    "Connecting…": ["Conectando…", "Connexion…", "Đang kết nối…"],
    "Connected": ["Conectado", "Connecté", "Đã kết nối"],
    "Connect a playback service": ["Conectar un servicio de reproducción", "Connecter un service de lecture", "Kết nối dịch vụ phát"],
    "Connect to Kodi": ["Conectar a Kodi", "Connecter Kodi", "Kết nối Kodi"],
    "Connect to Server": ["Conectar al servidor", "Connecter au serveur", "Kết nối máy chủ"],
    "Connect to create a private add-on link for Stremio on this computer.": ["Conecta para crear un enlace privado de Stremio en este equipo.", "Connectez pour créer un lien privé Stremio sur cet ordinateur.", "Kết nối để tạo liên kết tiện ích riêng tư cho Stremio trên máy tính này."],
    "Connect to create a private link for the selected playback device.": ["Conecta para crear un enlace privado para el dispositivo seleccionado.", "Connectez pour créer un lien privé pour l’appareil sélectionné.", "Kết nối để tạo liên kết riêng tư cho thiết bị phát đã chọn."],
    "Connections": ["Conexiones", "Connexions", "Kết nối"],
    "Copy Diagnostics": ["Copiar diagnóstico", "Copier le diagnostic", "Sao chép chẩn đoán"],
    "Copy Link": ["Copiar enlace", "Copier le lien", "Sao chép liên kết"],
    "✓ Copied": ["✓ Copiado", "✓ Copié", "✓ Đã sao chép"],
    "✓ Connected": ["✓ Conectado", "✓ Connecté", "✓ Đã kết nối"],
    "Credits": ["Créditos", "Crédits", "Ghi công"],
    "Current log": ["Registro actual", "Journal actuel", "Nhật ký hiện tại"],
    "Custom Trakt client": ["Cliente Trakt personalizado", "Client Trakt personnalisé", "Ứng dụng Trakt tùy chỉnh"],
    "Daylight": ["Claro", "Clair", "Sáng"],
    "Diagnostic Log": ["Registro de diagnóstico", "Journal de diagnostic", "Nhật ký chẩn đoán"],
    "Disconnect": ["Desconectar", "Déconnecter", "Ngắt kết nối"],
    "Discord Application IDs": ["IDs de aplicaciones de Discord", "ID des applications Discord", "ID ứng dụng Discord"],
    "Discord Presence": ["Presencia en Discord", "Présence Discord", "Trạng thái Discord"],
    "Discord disconnected": ["Discord desconectado", "Discord déconnecté", "Đã ngắt kết nối Discord"],
    "Discord paused": ["Discord en pausa", "Discord en pause", "Đã tạm dừng chia sẻ trên Discord"],
    "Discord snoozed": ["Discord suspendido", "Discord suspendu", "Tạm ẩn trạng thái Discord"],
    "Discord desktop connected.": ["Discord de escritorio conectado.", "Discord de bureau connecté.", "Đã kết nối ứng dụng Discord trên máy tính."],
    "Open Discord desktop in this session.": ["Abre Discord de escritorio en esta sesión.", "Ouvrez Discord de bureau dans cette session.", "Mở ứng dụng Discord trên máy tính trong phiên này."],
    "Open Discord desktop to connect.": ["Abre Discord de escritorio para conectar.", "Ouvrez Discord de bureau pour vous connecter.", "Mở ứng dụng Discord trên máy tính để kết nối."],
    "Discord desktop replied.": ["Discord de escritorio respondió.", "Discord de bureau a répondu.", "Ứng dụng Discord đã phản hồi."],
    "End Snooze": ["Reanudar", "Reprendre", "Tiếp tục chia sẻ"],
    "Ending snooze…": ["Reanudando…", "Reprise…", "Đang tiếp tục chia sẻ…"],
    "End snooze to share after restart": ["Reanuda para compartir después del reinicio", "Reprenez le partage après redémarrage", "Tiếp tục chia sẻ sau khi khởi động lại"],
    "Enter this code in a signed-in Jellyfin client under Quick Connect.": ["Introduce este código en un cliente Jellyfin con sesión iniciada, en Quick Connect.", "Saisissez ce code dans un client Jellyfin connecté, dans Quick Connect.", "Nhập mã này vào mục Quick Connect trong ứng dụng Jellyfin đã đăng nhập."],
    "Finish Setup": ["Terminar configuración", "Terminer la configuration", "Hoàn tất thiết lập"],
    "Finish Nuvio setup": ["Terminar configuración de Nuvio", "Terminer la configuration Nuvio", "Hoàn tất thiết lập Nuvio"],
    "General": ["General", "Général", "Chung"],
    "Get Quick Connect Code": ["Obtener código Quick Connect", "Obtenir le code Quick Connect", "Lấy mã Quick Connect"],
    "Glass": ["Cristal", "Verre", "Kính trong suốt"],
    "Hide episode names": ["Ocultar nombres de episodios", "Masquer les noms d’épisode", "Ẩn tên tập phim"],
    "Hide playback time": ["Ocultar tiempo de reproducción", "Masquer le temps de lecture", "Ẩn thời gian phát"],
    "Hide ratings": ["Ocultar valoraciones", "Masquer les notes", "Ẩn điểm đánh giá"],
    "Install the link as a Stremio add-on, then start playback.": ["Instala el enlace como complemento de Stremio y reproduce.", "Installez le lien comme extension Stremio, puis lancez la lecture.", "Cài đặt liên kết dưới dạng tiện ích Stremio, sau đó bắt đầu phát."],
    "Install the link as an add-on in Nuvio, then start playback.": ["Instala el enlace como complemento de Nuvio y reproduce.", "Installez le lien comme extension Nuvio, puis lancez la lecture.", "Cài đặt liên kết dưới dạng tiện ích Nuvio, sau đó bắt đầu phát."],
    "Language": ["Idioma", "Langue", "Ngôn ngữ"],
    "Launch at Login": ["Iniciar al iniciar sesión", "Lancer à l’ouverture de session", "Mở khi đăng nhập"],
    "Log file": ["Archivo de registro", "Fichier journal", "Tệp nhật ký"],
    "Looking for playback devices on your local network…": ["Buscando dispositivos en tu red local…", "Recherche d’appareils sur votre réseau local…", "Đang tìm thiết bị phát trên mạng nội bộ…"],
    "No supported playback devices found on this network. Enter the address in Advanced network setup.": ["No se encontraron dispositivos compatibles. Introduce la dirección en la configuración avanzada.", "Aucun appareil compatible trouvé. Saisissez l’adresse dans la configuration avancée.", "Không tìm thấy thiết bị phát được hỗ trợ. Nhập địa chỉ trong Cài đặt mạng nâng cao."],
    "Discovery is unavailable. Enter both addresses in Advanced network setup.": ["La detección no está disponible. Introduce ambas direcciones en la configuración avanzada.", "Détection indisponible. Saisissez les deux adresses dans la configuration avancée.", "Không thể tự động tìm thiết bị. Nhập cả hai địa chỉ trong Cài đặt mạng nâng cao."],
    "Manage": ["Gestionar", "Gérer", "Quản lý"],
    "Manage Nuvio": ["Gestionar Nuvio", "Gérer Nuvio", "Quản lý Nuvio"],
    "Midnight": ["Oscuro", "Sombre", "Tối"],
    "Movies": ["Películas", "Films", "Phim lẻ"],
    "Movie": ["Película", "Film", "Phim lẻ"],
    "Network": ["Red", "Réseau", "Mạng"],
    "Not connected": ["No conectado", "Non connecté", "Chưa kết nối"],
    "Nothing playing": ["Nada en reproducción", "Aucune lecture en cours", "Không có nội dung đang phát"],
    "No playback service connected": ["Ningún servicio conectado", "Aucun service connecté", "Chưa kết nối dịch vụ phát nào"],
    "No entries": ["Sin entradas", "Aucune entrée", "Không có mục nào"],
    "Now watching": ["Viendo ahora", "En cours de visionnage", "Đang xem"],
    "Open in Stremio": ["Abrir en Stremio", "Ouvrir dans Stremio", "Mở trong Stremio"],
    "Could not open Stremio. Use Copy Link and install it in Stremio.": ["No se pudo abrir Stremio. Copia el enlace e instálalo en Stremio.", "Impossible d’ouvrir Stremio. Copiez le lien et installez-le dans Stremio.", "Không mở được Stremio. Hãy sao chép liên kết và cài đặt trong Stremio."],
    "Connect Stremio first.": ["Conecta Stremio primero.", "Connectez Stremio d’abord.", "Hãy kết nối Stremio trước."],
    "Open Log Folder": ["Abrir carpeta de registros", "Ouvrir le dossier des journaux", "Mở thư mục nhật ký"],
    "Optional. Use OMDb to prefer IMDb ratings over TMDB ratings.": ["Opcional. Usa OMDb para priorizar valoraciones IMDb sobre TMDB.", "Facultatif. Utilisez OMDb pour privilégier les notes IMDb à celles de TMDB.", "Không bắt buộc. Dùng OMDb để ưu tiên điểm IMDb thay vì TMDB."],
    "Password": ["Contraseña", "Mot de passe", "Mật khẩu"],
    "Playback": ["Reproducción", "Lecture", "Phát nội dung"],
    "Playback device": ["Dispositivo de reproducción", "Appareil de lecture", "Thiết bị phát"],
    "Playback progress": ["Progreso de reproducción", "Progression de la lecture", "Tiến độ phát"],
    "Playback device (offline)": ["Dispositivo sin conexión", "Appareil hors ligne", "Thiết bị phát (ngoại tuyến)"],
    "Selected device (offline)": ["Dispositivo seleccionado (sin conexión)", "Appareil sélectionné (hors ligne)", "Thiết bị đã chọn (ngoại tuyến)"],
    "Paused": ["En pausa", "En pause", "Tạm dừng"],
    "Plex Server": ["Servidor Plex", "Serveur Plex", "Máy chủ Plex"],
    "Plex token": ["Token Plex", "Jeton Plex", "Mã thông báo Plex"],
    "Plex username": ["Usuario Plex", "Nom d’utilisateur Plex", "Tên người dùng Plex"],
    "Preferences": ["Preferencias", "Préférences", "Tùy chọn"],
    "Presence Source": ["Fuente de presencia", "Source de présence", "Nguồn trạng thái"],
    "Previous log": ["Registro anterior", "Journal précédent", "Nhật ký trước đó"],
    "Private IPv4 or .local hostname": ["IPv4 privada o nombre .local", "IPv4 privée ou nom .local", "IPv4 riêng tư hoặc tên máy chủ .local"],
    "Private add-on link": ["Enlace privado del complemento", "Lien privé de l’extension", "Liên kết tiện ích riêng tư"],
    "Private link copied.": ["Enlace privado copiado.", "Lien privé copié.", "Đã sao chép liên kết riêng tư."],
    "Link selected. Use your system Copy command.": ["Enlace seleccionado. Usa el comando Copiar del sistema.", "Lien sélectionné. Utilisez la commande Copier du système.", "Đã chọn liên kết. Hãy dùng lệnh Sao chép của hệ thống."],
    "Copy the selected link to continue.": ["Copia el enlace seleccionado para continuar.", "Copiez le lien sélectionné pour continuer.", "Sao chép liên kết đã chọn để tiếp tục."],
    "Quit": ["Salir", "Quitter", "Thoát"],
    "Quit ReelSignal": ["Salir de ReelSignal", "Quitter ReelSignal", "Thoát ReelSignal"],
    "Redirect URI": ["URI de redirección", "URI de redirection", "URI chuyển hướng"],
    "Reload": ["Recargar", "Recharger", "Tải lại"],
    "Retrying…": ["Reintentando…", "Nouvelle tentative…", "Đang thử lại…"],
    "Retry in": ["Reintento en", "Réessai dans", "Thử lại sau"],
    "Save Application IDs": ["Guardar IDs de aplicaciones", "Enregistrer les ID d’applications", "Lưu ID ứng dụng"],
    "Save Metadata Keys": ["Guardar claves de metadatos", "Enregistrer les clés de métadonnées", "Lưu khóa dữ liệu phim"],
    "Save Plex Connection": ["Guardar conexión Plex", "Enregistrer la connexion Plex", "Lưu kết nối Plex"],
    "Server URL": ["URL del servidor", "URL du serveur", "URL máy chủ"],
    "Set Up ReelSignal": ["Configurar ReelSignal", "Configurer ReelSignal", "Thiết lập ReelSignal"],
    "Series": ["Serie", "Série", "Phim bộ"],
    "Settings": ["Configuración", "Paramètres", "Cài đặt"],
    "Settings sections": ["Secciones de configuración", "Sections des paramètres", "Các mục cài đặt"],
    "Setup Guide": ["Guía de configuración", "Guide de configuration", "Hướng dẫn thiết lập"],
    "Share on Discord": ["Compartir en Discord", "Partager sur Discord", "Chia sẻ trên Discord"],
    "Shared playback progress": ["Progreso de reproducción compartido", "Progression de lecture partagée", "Tiến độ phát được chia sẻ"],
    "Show paused playback on Discord": ["Mostrar reproducción en pausa en Discord", "Afficher la lecture en pause sur Discord", "Hiển thị trạng thái tạm dừng trên Discord"],
    "Sign In to Emby": ["Iniciar sesión en Emby", "Se connecter à Emby", "Đăng nhập Emby"],
    "Sign In to Jellyfin": ["Iniciar sesión en Jellyfin", "Se connecter à Jellyfin", "Đăng nhập Jellyfin"],
    "Sign In to Plex": ["Iniciar sesión en Plex", "Se connecter à Plex", "Đăng nhập Plex"],
    "Sign In with QR Code": ["Iniciar sesión con código QR", "Se connecter avec un code QR", "Đăng nhập bằng mã QR"],
    "Scan the QR code or open the activation page, then enter this code.": ["Escanea el código QR o abre la página de activación e introduce este código.", "Scannez le code QR ou ouvrez la page d’activation, puis saisissez ce code.", "Quét mã QR hoặc mở trang kích hoạt, sau đó nhập mã này."],
    "Trakt activation QR code": ["Código QR de activación de Trakt", "Code QR d’activation de Trakt", "Mã QR kích hoạt Trakt"],
    "Open Activation Page": ["Abrir página de activación", "Ouvrir la page d’activation", "Mở trang kích hoạt"],
    "Waiting for approval": ["Esperando aprobación", "En attente d’approbation", "Đang chờ xác nhận"],
    "Waiting for approval…": ["Esperando aprobación…", "En attente d’approbation…", "Đang chờ xác nhận…"],
    "Sign In to Trakt": ["Iniciar sesión en Trakt", "Se connecter à Trakt", "Đăng nhập Trakt"],
    "Sign in with legacy token": ["Iniciar sesión con token anterior", "Connexion avec ancien jeton", "Đăng nhập bằng mã thông báo cũ"],
    "Sign-in method": ["Método de inicio de sesión", "Méthode de connexion", "Phương thức đăng nhập"],
    "Signed out": ["Sesión cerrada", "Déconnecté", "Đã đăng xuất"],
    "Skip": ["Omitir", "Ignorer", "Bỏ qua"],
    "Snooze": ["Suspender", "Suspendre", "Tạm ẩn"],
    "Snooze sharing": ["Suspender compartir", "Suspendre le partage", "Tạm ẩn chia sẻ"],
    "Start playback to preview the Discord activity.": ["Inicia la reproducción para previsualizar la actividad de Discord.", "Lancez la lecture pour prévisualiser l’activité Discord.", "Bắt đầu phát để xem trước trạng thái Discord."],
    "Activity sent to Discord": ["Actividad enviada a Discord", "Activité envoyée à Discord", "Đã gửi trạng thái đến Discord"],
    "Activity ready · Discord unavailable": ["Actividad lista · Discord no disponible", "Activité prête · Discord indisponible", "Trạng thái đã sẵn sàng · Không kết nối được Discord"],
    "Sharing is paused.": ["El uso compartido está en pausa.", "Le partage est en pause.", "Đang tạm dừng chia sẻ."],
    "System": ["Sistema", "Système", "Theo hệ thống"],
    "TV shows": ["Series de TV", "Séries TV", "Phim truyền hình"],
    "Test Connection": ["Probar conexión", "Tester la connexion", "Kiểm tra kết nối"],
    "This computer": ["Este equipo", "Cet ordinateur", "Máy tính này"],
    "This product uses the TMDB API but is not endorsed or certified by TMDB.": ["Este producto usa la API de TMDB, pero TMDB no lo avala ni certifica.", "Ce produit utilise l’API TMDB, mais n’est ni approuvé ni certifié par TMDB.", "Sản phẩm này sử dụng API TMDB nhưng không được TMDB xác nhận hoặc chứng nhận."],
    "Until next title": ["Hasta el próximo título", "Jusqu’au prochain titre", "Đến phim tiếp theo"],
    "Until the next title": ["Hasta el próximo título", "Jusqu’au prochain titre", "Đến phim tiếp theo"],
    "Unavailable": ["No disponible", "Indisponible", "Không khả dụng"],
    "Update available": ["Actualización disponible", "Mise à jour disponible", "Có bản cập nhật"],
    "Updates": ["Actualizaciones", "Mises à jour", "Bản cập nhật"],
    "Use ReelSignal’s default": ["Usar el valor predeterminado de ReelSignal", "Utiliser la valeur par défaut de ReelSignal", "Dùng giá trị mặc định của ReelSignal"],
    "Use an existing Kodi web interface that you control. ReelSignal only reads playback.": ["Usa una interfaz web de Kodi que controles. ReelSignal solo lee la reproducción.", "Utilisez une interface web Kodi que vous contrôlez. ReelSignal lit uniquement l’état de lecture.", "Dùng giao diện web Kodi do bạn quản lý. ReelSignal chỉ đọc trạng thái phát."],
    "Username": ["Nombre de usuario", "Nom d’utilisateur", "Tên người dùng"],
    "Username and password": ["Usuario y contraseña", "Nom d’utilisateur et mot de passe", "Tên người dùng và mật khẩu"],
    "Waiting for browser": ["Esperando al navegador", "En attente du navigateur", "Đang chờ trình duyệt"],
    "Waiting for browser…": ["Esperando al navegador…", "En attente du navigateur…", "Đang chờ trình duyệt…"],
    "Waiting for installation": ["Esperando instalación", "En attente de l’installation", "Đang chờ cài đặt"],
    "Waiting for add-on installation": ["Esperando instalación del complemento", "En attente de l’extension", "Đang chờ cài đặt tiện ích"],
    "Waiting for approval or playback": ["Esperando aprobación o reproducción", "En attente d’approbation ou de lecture", "Đang chờ xác nhận hoặc phát nội dung"],
    "Waiting for playback": ["Esperando reproducción", "En attente de lecture", "Đang chờ phát nội dung"],
    "Waiting for Nuvio playback": ["Esperando reproducción de Nuvio", "En attente de lecture Nuvio", "Đang chờ Nuvio phát nội dung"],
    "Saved Stremio port is in use. Retrying the same private link.": ["Puerto de Stremio en uso. Reintentando el mismo enlace.", "Port Stremio occupé. Nouvelle tentative avec le même lien.", "Cổng Stremio đã lưu đang được sử dụng. Đang thử lại với liên kết riêng tư cũ."],
    "Could not start the saved Stremio receiver. Retrying.": ["No se pudo iniciar el receptor de Stremio. Reintentando.", "Impossible de démarrer le récepteur Stremio. Nouvelle tentative.", "Không khởi động được bộ nhận Stremio đã lưu. Đang thử lại."],
    "Receiver unavailable": ["Receptor no disponible", "Récepteur indisponible", "Không kết nối được bộ nhận"],
    "Nuvio receiver unavailable": ["Receptor de Nuvio no disponible", "Récepteur Nuvio indisponible", "Không kết nối được bộ nhận Nuvio"],
    "Saved network is unavailable. Retrying the same private link.": ["Red guardada no disponible. Reintentando el mismo enlace.", "Réseau enregistré indisponible. Nouvelle tentative avec le même lien.", "Mạng đã lưu không khả dụng. Đang thử lại với liên kết riêng tư cũ."],
    "Saved address or port is unavailable. Retrying the same private link.": ["Dirección o puerto no disponible. Reintentando el mismo enlace.", "Adresse ou port indisponible. Nouvelle tentative avec le même lien.", "Địa chỉ hoặc cổng đã lưu không khả dụng. Đang thử lại với liên kết riêng tư cũ."],
    "Working…": ["Procesando…", "En cours…", "Đang xử lý…"],
    "Add a TMDB credential for artwork and ratings. Playback works without it.": ["Añade una clave TMDB para imágenes y valoraciones. La reproducción funciona sin ella.", "Ajoutez une clé TMDB pour les images et notes. La lecture fonctionne sans.", "Thêm khóa TMDB để hiển thị hình ảnh và điểm đánh giá. Vẫn theo dõi nội dung phát nếu không có khóa."],
    "Add a TMDB credential in Settings for title, artwork and ratings.": ["Añade una clave TMDB en Configuración para títulos, imágenes y valoraciones.", "Ajoutez une clé TMDB dans les paramètres pour les titres, images et notes.", "Thêm khóa TMDB trong Cài đặt để hiển thị tên phim, hình ảnh và điểm đánh giá."],
    "ReelSignal has received playback.": ["ReelSignal ha recibido la reproducción.", "ReelSignal a reçu la lecture.", "ReelSignal đã nhận được thông tin phát."],
    "Start playback in your connected service.": ["Inicia la reproducción en el servicio conectado.", "Lancez la lecture sur le service connecté.", "Bắt đầu phát nội dung trong dịch vụ đã kết nối."],
    "Connect one of your playback services.": ["Conecta uno de tus servicios de reproducción.", "Connectez l’un de vos services de lecture.", "Kết nối một trong các dịch vụ phát của bạn."],
    "Redacted diagnostics copied.": ["Diagnóstico anonimizado copiado.", "Diagnostic anonymisé copié.", "Đã sao chép thông tin chẩn đoán đã ẩn dữ liệu nhạy cảm."],
    "Redacted diagnostics selected. Use your system Copy command.": ["Diagnóstico anonimizado seleccionado. Usa Copiar.", "Diagnostic anonymisé sélectionné. Utilisez Copier.", "Đã chọn thông tin chẩn đoán đã ẩn dữ liệu nhạy cảm. Dùng lệnh Sao chép của hệ thống."],
    "remaining": ["restante", "restant", "còn lại"],
    "elapsed": ["transcurrido", "écoulé", "đã phát"],
    "total": ["total", "total", "tổng"],
    "Version": ["Versión", "Version", "Phiên bản"],
    "Open": ["Abrir", "Ouvrir", "Mở"],
    "on": ["en", "sur", "trên"],
  };

  function resolve(choice, preferred = []) {
    if (choice === "en") return "en";
    const candidates = choice === "system" || !choice ? preferred : [choice];
    for (const candidate of candidates) {
      const language = String(candidate).toLowerCase().split(/[-_]/)[0];
      if (language === "en" || languages.includes(language)) return language;
    }
    return "en";
  }
  function translate(language, value) {
    if (typeof value !== "string") return value;
    return entries[value]?.[languages.indexOf(language)] || value;
  }
  function collect(document) {
    const records = [];
    if (!document.createTreeWalker || typeof NodeFilter === "undefined") return records;
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    while (walker.nextNode()) {
      const node = walker.currentNode;
      if (node.parentElement?.closest("script,style")) continue;
      const original = node.nodeValue;
      if (entries[original.trim()]) records.push({ node, original });
    }
    for (const element of document.querySelectorAll("[title],[aria-label],[placeholder]")) {
      for (const attribute of ["title","aria-label","placeholder"]) {
        const original = element.getAttribute(attribute);
        if (entries[original]) records.push({ element, attribute, original });
      }
    }
    return records;
  }
  function apply(records, language) {
    for (const record of records) {
      if (record.node?.isConnected) {
        const key = record.original.trim();
        record.node.nodeValue = record.original.replace(key, translate(language, key));
      } else if (record.element?.isConnected) {
        record.element.setAttribute(record.attribute, translate(language, record.original));
      }
    }
  }
  return { resolve, translate, collect, apply };
})();
