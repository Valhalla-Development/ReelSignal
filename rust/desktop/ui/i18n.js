"use strict";

// Keep wire payloads, provider IDs and media titles untranslated. Strings not
// yet in a locale stay in their original English rather than guessing.
const ReelI18n = (() => {
  const languages = ["es", "fr"];
  const entries = {
    "1 hour": ["1 hora", "1 heure"],
    "30 minutes": ["30 minutos", "30 minutes"],
    "Advanced": ["Avanzado", "Avancé"],
    "Advanced connection": ["Conexión avanzada", "Connexion avancée"],
    "Advanced network setup": ["Configuración de red avanzada", "Configuration réseau avancée"],
    "Any device": ["Cualquier dispositivo", "Tous les appareils"],
    "Appearance": ["Apariencia", "Apparence"],
    "Artwork and Ratings": ["Imágenes y valoraciones", "Illustrations et notes"],
    "Automatic": ["Automático", "Automatique"],
    "Back": ["Atrás", "Retour"],
    "Cancel": ["Cancelar", "Annuler"],
    "Check Discord": ["Comprobar Discord", "Vérifier Discord"],
    "Check for Updates": ["Buscar actualizaciones", "Rechercher les mises à jour"],
    "Checking": ["Comprobando", "Vérification"],
    "Checking…": ["Comprobando…", "Vérification…"],
    "Checking playback…": ["Comprobando reproducción…", "Vérification de la lecture…"],
    "Checking Discord…": ["Comprobando Discord…", "Vérification de Discord…"],
    "Choose Playback Source": ["Elegir fuente de reproducción", "Choisir la source de lecture"],
    "Choose a playback device": ["Elegir dispositivo", "Choisir un appareil"],
    "Client ID": ["ID de cliente", "ID client"],
    "Connect": ["Conectar", "Connecter"],
    "Connecting…": ["Conectando…", "Connexion…"],
    "Connected": ["Conectado", "Connecté"],
    "Connect a playback service": ["Conectar un servicio de reproducción", "Connecter un service de lecture"],
    "Connect to Kodi": ["Conectar a Kodi", "Connecter Kodi"],
    "Connect to Server": ["Conectar al servidor", "Connecter au serveur"],
    "Connect to create a private add-on link for Stremio on this computer.": ["Conecta para crear un enlace privado de Stremio en este equipo.", "Connectez pour créer un lien privé Stremio sur cet ordinateur."],
    "Connect to create a private link for the selected playback device.": ["Conecta para crear un enlace privado para el dispositivo seleccionado.", "Connectez pour créer un lien privé pour l’appareil sélectionné."],
    "Connections": ["Conexiones", "Connexions"],
    "Copy Diagnostics": ["Copiar diagnóstico", "Copier le diagnostic"],
    "Copy Link": ["Copiar enlace", "Copier le lien"],
    "✓ Copied": ["✓ Copiado", "✓ Copié"],
    "✓ Connected": ["✓ Conectado", "✓ Connecté"],
    "Credits": ["Créditos", "Crédits"],
    "Current log": ["Registro actual", "Journal actuel"],
    "Custom Trakt client": ["Cliente Trakt personalizado", "Client Trakt personnalisé"],
    "Daylight": ["Claro", "Clair"],
    "Diagnostic Log": ["Registro de diagnóstico", "Journal de diagnostic"],
    "Disconnect": ["Desconectar", "Déconnecter"],
    "Discord Application IDs": ["IDs de aplicaciones de Discord", "ID des applications Discord"],
    "Discord Presence": ["Presencia en Discord", "Présence Discord"],
    "Discord disconnected": ["Discord desconectado", "Discord déconnecté"],
    "Discord paused": ["Discord en pausa", "Discord en pause"],
    "Discord snoozed": ["Discord suspendido", "Discord suspendu"],
    "Discord desktop connected.": ["Discord de escritorio conectado.", "Discord de bureau connecté."],
    "Open Discord desktop in this session.": ["Abre Discord de escritorio en esta sesión.", "Ouvrez Discord de bureau dans cette session."],
    "Open Discord desktop to connect.": ["Abre Discord de escritorio para conectar.", "Ouvrez Discord de bureau pour vous connecter."],
    "Discord desktop replied.": ["Discord de escritorio respondió.", "Discord de bureau a répondu."],
    "End Snooze": ["Reanudar", "Reprendre"],
    "Ending snooze…": ["Reanudando…", "Reprise…"],
    "End snooze to share after restart": ["Reanuda para compartir después del reinicio", "Reprenez le partage après redémarrage"],
    "Enter this code in a signed-in Jellyfin client under Quick Connect.": ["Introduce este código en un cliente Jellyfin con sesión iniciada, en Quick Connect.", "Saisissez ce code dans un client Jellyfin connecté, dans Quick Connect."],
    "Finish Setup": ["Terminar configuración", "Terminer la configuration"],
    "Finish Nuvio setup": ["Terminar configuración de Nuvio", "Terminer la configuration Nuvio"],
    "General": ["General", "Général"],
    "Get Quick Connect Code": ["Obtener código Quick Connect", "Obtenir le code Quick Connect"],
    "Glass": ["Cristal", "Verre"],
    "Hide episode names": ["Ocultar nombres de episodios", "Masquer les noms d’épisode"],
    "Hide playback time": ["Ocultar tiempo de reproducción", "Masquer le temps de lecture"],
    "Hide ratings": ["Ocultar valoraciones", "Masquer les notes"],
    "Install the link as a Stremio add-on, then start playback.": ["Instala el enlace como complemento de Stremio y reproduce.", "Installez le lien comme extension Stremio, puis lancez la lecture."],
    "Install the link as an add-on in Nuvio, then start playback.": ["Instala el enlace como complemento de Nuvio y reproduce.", "Installez le lien comme extension Nuvio, puis lancez la lecture."],
    "Language": ["Idioma", "Langue"],
    "Launch at Login": ["Iniciar al iniciar sesión", "Lancer à l’ouverture de session"],
    "Log file": ["Archivo de registro", "Fichier journal"],
    "Looking for playback devices on your local network…": ["Buscando dispositivos en tu red local…", "Recherche d’appareils sur votre réseau local…"],
    "No supported playback devices found on this network. Enter the address in Advanced network setup.": ["No se encontraron dispositivos compatibles. Introduce la dirección en la configuración avanzada.", "Aucun appareil compatible trouvé. Saisissez l’adresse dans la configuration avancée."],
    "Discovery is unavailable. Enter both addresses in Advanced network setup.": ["La detección no está disponible. Introduce ambas direcciones en la configuración avanzada.", "Détection indisponible. Saisissez les deux adresses dans la configuration avancée."],
    "Manage": ["Gestionar", "Gérer"],
    "Manage Nuvio": ["Gestionar Nuvio", "Gérer Nuvio"],
    "Midnight": ["Oscuro", "Sombre"],
    "Movies": ["Películas", "Films"],
    "Movie": ["Película", "Film"],
    "Network": ["Red", "Réseau"],
    "Not connected": ["No conectado", "Non connecté"],
    "Nothing playing": ["Nada en reproducción", "Aucune lecture en cours"],
    "No playback service connected": ["Ningún servicio conectado", "Aucun service connecté"],
    "No entries": ["Sin entradas", "Aucune entrée"],
    "Now watching": ["Viendo ahora", "En cours de visionnage"],
    "Open in Stremio": ["Abrir en Stremio", "Ouvrir dans Stremio"],
    "Could not open Stremio. Use Copy Link and install it in Stremio.": ["No se pudo abrir Stremio. Copia el enlace e instálalo en Stremio.", "Impossible d’ouvrir Stremio. Copiez le lien et installez-le dans Stremio."],
    "Connect Stremio first.": ["Conecta Stremio primero.", "Connectez Stremio d’abord."],
    "Open Log Folder": ["Abrir carpeta de registros", "Ouvrir le dossier des journaux"],
    "Optional. Use OMDb to prefer IMDb ratings over TMDB ratings.": ["Opcional. Usa OMDb para priorizar valoraciones IMDb sobre TMDB.", "Facultatif. Utilisez OMDb pour privilégier les notes IMDb à celles de TMDB."],
    "Password": ["Contraseña", "Mot de passe"],
    "Playback": ["Reproducción", "Lecture"],
    "Playback device": ["Dispositivo de reproducción", "Appareil de lecture"],
    "Playback progress": ["Progreso de reproducción", "Progression de la lecture"],
    "Playback device (offline)": ["Dispositivo sin conexión", "Appareil hors ligne"],
    "Selected device (offline)": ["Dispositivo seleccionado (sin conexión)", "Appareil sélectionné (hors ligne)"],
    "Paused": ["En pausa", "En pause"],
    "Plex Server": ["Servidor Plex", "Serveur Plex"],
    "Plex token": ["Token Plex", "Jeton Plex"],
    "Plex username": ["Usuario Plex", "Nom d’utilisateur Plex"],
    "Preferences": ["Preferencias", "Préférences"],
    "Presence Source": ["Fuente de presencia", "Source de présence"],
    "Previous log": ["Registro anterior", "Journal précédent"],
    "Private IPv4 or .local hostname": ["IPv4 privada o nombre .local", "IPv4 privée ou nom .local"],
    "Private add-on link": ["Enlace privado del complemento", "Lien privé de l’extension"],
    "Private link copied.": ["Enlace privado copiado.", "Lien privé copié."],
    "Link selected. Use your system Copy command.": ["Enlace seleccionado. Usa el comando Copiar del sistema.", "Lien sélectionné. Utilisez la commande Copier du système."],
    "Copy the selected link to continue.": ["Copia el enlace seleccionado para continuar.", "Copiez le lien sélectionné pour continuer."],
    "Quit": ["Salir", "Quitter"],
    "Quit ReelSignal": ["Salir de ReelSignal", "Quitter ReelSignal"],
    "Redirect URI": ["URI de redirección", "URI de redirection"],
    "Reload": ["Recargar", "Recharger"],
    "Retrying…": ["Reintentando…", "Nouvelle tentative…"],
    "Retry in": ["Reintento en", "Réessai dans"],
    "Save Application IDs": ["Guardar IDs de aplicaciones", "Enregistrer les ID d’applications"],
    "Save Metadata Keys": ["Guardar claves de metadatos", "Enregistrer les clés de métadonnées"],
    "Save Plex Connection": ["Guardar conexión Plex", "Enregistrer la connexion Plex"],
    "Server URL": ["URL del servidor", "URL du serveur"],
    "Set Up ReelSignal": ["Configurar ReelSignal", "Configurer ReelSignal"],
    "Series": ["Serie", "Série"],
    "Settings": ["Configuración", "Paramètres"],
    "Settings sections": ["Secciones de configuración", "Sections des paramètres"],
    "Setup Guide": ["Guía de configuración", "Guide de configuration"],
    "Share on Discord": ["Compartir en Discord", "Partager sur Discord"],
    "Shared playback progress": ["Progreso de reproducción compartido", "Progression de lecture partagée"],
    "Show paused playback on Discord": ["Mostrar reproducción en pausa en Discord", "Afficher la lecture en pause sur Discord"],
    "Sign In to Emby": ["Iniciar sesión en Emby", "Se connecter à Emby"],
    "Sign In to Jellyfin": ["Iniciar sesión en Jellyfin", "Se connecter à Jellyfin"],
    "Sign In to Plex": ["Iniciar sesión en Plex", "Se connecter à Plex"],
    "Sign In with QR Code": ["Iniciar sesión con código QR", "Se connecter avec un code QR"],
    "Scan the QR code or open the activation page, then enter this code.": ["Escanea el código QR o abre la página de activación e introduce este código.", "Scannez le code QR ou ouvrez la page d’activation, puis saisissez ce code."],
    "Trakt activation QR code": ["Código QR de activación de Trakt", "Code QR d’activation de Trakt"],
    "Open Activation Page": ["Abrir página de activación", "Ouvrir la page d’activation"],
    "Waiting for approval": ["Esperando aprobación", "En attente d’approbation"],
    "Waiting for approval…": ["Esperando aprobación…", "En attente d’approbation…"],
    "Sign In to Trakt": ["Iniciar sesión en Trakt", "Se connecter à Trakt"],
    "Sign in with legacy token": ["Iniciar sesión con token anterior", "Connexion avec ancien jeton"],
    "Sign-in method": ["Método de inicio de sesión", "Méthode de connexion"],
    "Signed out": ["Sesión cerrada", "Déconnecté"],
    "Skip": ["Omitir", "Ignorer"],
    "Snooze": ["Suspender", "Suspendre"],
    "Snooze sharing": ["Suspender compartir", "Suspendre le partage"],
    "Start playback to preview the Discord activity.": ["Inicia la reproducción para previsualizar la actividad de Discord.", "Lancez la lecture pour prévisualiser l’activité Discord."],
    "Activity sent to Discord": ["Actividad enviada a Discord", "Activité envoyée à Discord"],
    "Activity ready · Discord unavailable": ["Actividad lista · Discord no disponible", "Activité prête · Discord indisponible"],
    "Sharing is paused.": ["El uso compartido está en pausa.", "Le partage est en pause."],
    "System": ["Sistema", "Système"],
    "TV shows": ["Series de TV", "Séries TV"],
    "Test Connection": ["Probar conexión", "Tester la connexion"],
    "This computer": ["Este equipo", "Cet ordinateur"],
    "This product uses the TMDB API but is not endorsed or certified by TMDB.": ["Este producto usa la API de TMDB, pero TMDB no lo avala ni certifica.", "Ce produit utilise l’API TMDB, mais n’est ni approuvé ni certifié par TMDB."],
    "Until next title": ["Hasta el próximo título", "Jusqu’au prochain titre"],
    "Until the next title": ["Hasta el próximo título", "Jusqu’au prochain titre"],
    "Unavailable": ["No disponible", "Indisponible"],
    "Update available": ["Actualización disponible", "Mise à jour disponible"],
    "Updates": ["Actualizaciones", "Mises à jour"],
    "Use ReelSignal’s default": ["Usar el valor predeterminado de ReelSignal", "Utiliser la valeur par défaut de ReelSignal"],
    "Use an existing Kodi web interface that you control. ReelSignal only reads playback.": ["Usa una interfaz web de Kodi que controles. ReelSignal solo lee la reproducción.", "Utilisez une interface web Kodi que vous contrôlez. ReelSignal lit uniquement l’état de lecture."],
    "Username": ["Nombre de usuario", "Nom d’utilisateur"],
    "Username and password": ["Usuario y contraseña", "Nom d’utilisateur et mot de passe"],
    "Waiting for browser": ["Esperando al navegador", "En attente du navigateur"],
    "Waiting for browser…": ["Esperando al navegador…", "En attente du navigateur…"],
    "Waiting for installation": ["Esperando instalación", "En attente de l’installation"],
    "Waiting for add-on installation": ["Esperando instalación del complemento", "En attente de l’extension"],
    "Waiting for approval or playback": ["Esperando aprobación o reproducción", "En attente d’approbation ou de lecture"],
    "Waiting for playback": ["Esperando reproducción", "En attente de lecture"],
    "Waiting for Nuvio playback": ["Esperando reproducción de Nuvio", "En attente de lecture Nuvio"],
    "Saved Stremio port is in use. Retrying the same private link.": ["Puerto de Stremio en uso. Reintentando el mismo enlace.", "Port Stremio occupé. Nouvelle tentative avec le même lien."],
    "Could not start the saved Stremio receiver. Retrying.": ["No se pudo iniciar el receptor de Stremio. Reintentando.", "Impossible de démarrer le récepteur Stremio. Nouvelle tentative."],
    "Receiver unavailable": ["Receptor no disponible", "Récepteur indisponible"],
    "Nuvio receiver unavailable": ["Receptor de Nuvio no disponible", "Récepteur Nuvio indisponible"],
    "Saved network is unavailable. Retrying the same private link.": ["Red guardada no disponible. Reintentando el mismo enlace.", "Réseau enregistré indisponible. Nouvelle tentative avec le même lien."],
    "Saved address or port is unavailable. Retrying the same private link.": ["Dirección o puerto no disponible. Reintentando el mismo enlace.", "Adresse ou port indisponible. Nouvelle tentative avec le même lien."],
    "Working…": ["Procesando…", "En cours…"],
    "Add a TMDB credential for artwork and ratings. Playback works without it.": ["Añade una clave TMDB para imágenes y valoraciones. La reproducción funciona sin ella.", "Ajoutez une clé TMDB pour les images et notes. La lecture fonctionne sans."],
    "Add a TMDB credential in Settings for title, artwork and ratings.": ["Añade una clave TMDB en Configuración para títulos, imágenes y valoraciones.", "Ajoutez une clé TMDB dans les paramètres pour les titres, images et notes."],
    "ReelSignal has received playback.": ["ReelSignal ha recibido la reproducción.", "ReelSignal a reçu la lecture."],
    "Start playback in your connected service.": ["Inicia la reproducción en el servicio conectado.", "Lancez la lecture sur le service connecté."],
    "Connect one of your playback services.": ["Conecta uno de tus servicios de reproducción.", "Connectez l’un de vos services de lecture."],
    "Redacted diagnostics copied.": ["Diagnóstico anonimizado copiado.", "Diagnostic anonymisé copié."],
    "Redacted diagnostics selected. Use your system Copy command.": ["Diagnóstico anonimizado seleccionado. Usa Copiar.", "Diagnostic anonymisé sélectionné. Utilisez Copier."],
    "remaining": ["restante", "restant"],
    "elapsed": ["transcurrido", "écoulé"],
    "total": ["total", "total"],
    "Version": ["Versión", "Version"],
    "Open": ["Abrir", "Ouvrir"],
    "on": ["en", "sur"],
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
