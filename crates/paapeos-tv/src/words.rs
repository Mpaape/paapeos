//! Every sentence the application shows, in English, Spanish and Portuguese:
//! one table, three languages, and nothing on the screen from outside it
//! (the words of a title, a person, a library and a service are their own).
//!
//! The table is static text: nothing is built when the application starts. A
//! sentence that lacks a language does not compile. A `{name}` in one is put
//! in by who shows it.

use paapeos_core::presentation::i18n::Lang;

/// The sentences of the viewer's language, as they are handed around.
pub type Tr = &'static Words;

macro_rules! table {
    ($($name:ident: $en:literal, $es:literal, $pt:literal;)*) => {
        /// Every sentence of one language, each named after what it says in
        /// English.
        #[derive(Debug, PartialEq, Eq)]
        #[allow(missing_docs)]
        pub struct Words {
            $(pub $name: &'static str,)*
        }

        const EN: Words = Words { $($name: $en,)* };
        const ES: Words = Words { $($name: $es,)* };
        const PT: Words = Words { $($name: $pt,)* };

        /// Every entry by its name, to check the table with.
        #[cfg(test)]
        const ALL: &[(&str, [&str; 3])] = &[$((stringify!($name), [$en, $es, $pt]),)*];
    };
}

table! {
    season_episode_short: "S{s} E{e}", "T{s} E{e}", "T{s} E{e}";
    season_episode: "Season {s}, episode {e}", "Temporada {s}, episodio {e}", "Temporada {s}, episódio {e}";
    n_min: "{n} min", "{n} min", "{n} min";
    film: "Film", "Película", "Filme";
    n_min_left: "{n} min left", "Quedan {n} min", "faltam {n} min";
    next: "next", "siguiente", "próximo";
    n_left_to_watch: "{n} left to watch", "Te faltan {n}", "faltam {n} para ver";
    season_n: "Season {n}", "Temporada {n}", "Temporada {n}";
    continue_watching: "Continue watching", "Seguir viendo", "Continue assistindo";
    recently_added: "Recently added", "Añadidos hace poco", "Adicionados há pouco";
    see_all: "See all", "Ver todo", "Ver tudo";
    part_of_it_is_not_answering: "Part of it is not answering now.", "Una parte no responde ahora.", "Uma parte não está respondendo agora.";
    it_is_not_answering_now: "It is not answering now.", "No responde ahora.", "Não está respondendo agora.";
    nothing_to_watch_here_yet: "Nothing to watch here yet.", "Todavía no hay nada que ver aquí.", "Ainda não há nada para assistir aqui.";
    continue_where_you_left_off: "Continue where you left off", "Sigue donde lo dejaste", "Continue de onde parou";
    next_episode: "Next episode", "Siguiente episodio", "Próximo episódio";
    just_added: "Just added", "Recién añadido", "Adicionado há pouco";
    episodes: "Episodes", "Episodios", "Episódios";
    details: "Details", "Detalles", "Detalhes";
    continue_word: "Continue", "Continuar", "Continuar";
    watch: "Watch", "Ver", "Assistir";
    next_page: "Next page", "Página siguiente", "Próxima página";
    from_the_beginning: "From the beginning", "Desde el principio", "Do início";
    s_1_season_here: "1 season here", "1 temporada aquí", "1 temporada na biblioteca";
    n_seasons_here: "{n} seasons here", "{n} temporadas aquí", "{n} temporadas na biblioteca";
    subtitles: "Subtitles", "Subtítulos", "Legendas";
    w_of_n_watched: "{w} of {n} watched", "{w} de {n} vistos", "{w} de {n} vistos";
    nothing_here_yet: "Nothing here yet.", "Todavía no hay nada aquí.", "Nada aqui ainda.";
    n_left: "{n} left", "Quedan {n}", "faltam {n}";
    title_is_available: "{title} is available.", "{title} ya está disponible.", "{title} está disponível.";
    h_h_n_min_left: "{h} h {n} min left", "Quedan {h} h {n} min", "faltam {h} h {n} min";
    the_download_stopped: "the download stopped.", "la descarga se detuvo.", "o download parou.";
    it_arrived_and_could_not_be: "it arrived and could not be put in the library.", "llegó y no se pudo guardar en la biblioteca.", "chegou e não pôde ser guardado na biblioteca.";
    asked: "Asked", "Pedido", "Pedido";
    approved_how_far_it_is_could: "Approved. How far it is could not be read.", "Aprobado. No se pudo saber hasta dónde va.", "Aprovado. Não foi possível saber o andamento.";
    approved: "Approved", "Aprobado", "Aprovado";
    searching: "Searching", "Buscando", "Procurando";
    downloading: "Downloading", "Descargando", "Baixando";
    stuck: "Stuck", "Atascado", "Parado";
    failed: "Failed", "Falló", "Falhou";
    declined: "Declined", "Rechazado", "Recusado";
    arrived: "Arrived", "Llegó", "Chegou";
    part_of_it_arrived: "Part of it arrived", "Llegó una parte", "Chegou em parte";
    ready: "Ready", "Listo", "Pronto";
    series: "Series", "Serie", "Série";
    asked_by_who: "asked by {who}", "pedido por {who}", "pedido por {who}";
    it_is_in_the_house_find: "It is in the library: find it there.", "Ya está en la biblioteca: búscalo allí.", "Já está na biblioteca: procure lá.";
    open: "Open", "Abrir", "Abrir";
    n_downloading: "{n} downloading", "{n} descargando", "{n} baixando";
    n_on_the_way: "{n} on the way", "{n} en camino", "{n} a caminho";
    n_with_a_problem: "{n} with a problem", "{n} con un problema", "{n} com problema";
    requests: "Requests", "Pedidos", "Pedidos";
    nothing_was_asked_for_search_for: "Nothing was asked for. Search for a title to ask for it.", "No se pidió nada. Busca un título para pedirlo.", "Nada foi pedido. Busque um título para pedir.";
    requests_on_their_way: "Requests on their way", "Pedidos en camino", "Pedidos a caminho";
    none: "None", "Ninguno", "Nenhuma";
    subtitles_languages: "Subtitles: {languages}", "Subtítulos: {languages}", "Legendas: {languages}";
    found_it_is_there_when_you: "Subtitle found.", "Subtítulo encontrado.", "Legenda encontrada.";
    ready_to_watch: "Ready to watch", "Listos", "Pronta";
    none_was_found_for_now: "None was found for now.", "Por ahora no se encontró ninguno.", "Nenhuma encontrada por enquanto.";
    the_search_failed: "The search failed.", "La búsqueda falló.", "A busca falhou.";
    not_there: "Not there", "No están", "Não há";
    searching_for_language: "Searching for {language}…", "Buscando {language}…", "Procurando {language}…";
    ask_for_language: "Ask for {language}", "Pedir {language}", "Pedir {language}";
    in_the_house: "In the library", "En la biblioteca", "Na biblioteca";
    on_its_way: "On its way", "En camino", "A caminho";
    partly_in_the_house: "Partly in the library", "En la biblioteca en parte", "Na biblioteca em parte";
    can_be_asked_for: "Can be asked for", "Se puede pedir", "Pode ser pedido";
    permission_required: "Permission required", "Hace falta permiso", "Sem permissão para pedir";
    unavailable: "Unavailable", "No disponible", "Indisponível";
    request: "Request", "Pedir", "Pedir";
    space: "Space", "Espacio", "Espaço";
    delete: "Delete", "Borrar", "Apagar";
    clear: "Clear", "Limpiar", "Limpar";
    wakes_from_here: "wakes from here", "se enciende desde aquí", "pode ser ligado daqui";
    it_opens_in_the_application_this: "It opens in the application this television has for it.", "Se abre en la aplicación que esta TV tiene para él.", "Abre no aplicativo que esta televisão tem para ele.";
    it_does_not_open_on_this: "It does not open on this television.", "No se abre en esta TV.", "Não abre nesta televisão.";
    play: "Play", "Jugar", "Jogar";
    continue_playing: "Continue playing", "Seguir jugando", "Continuar jogando";
    somebody: "Somebody", "Alguien", "Alguém";
    person_sends_game: "{person} sends {game}.", "{person} envía {game}.", "{person} enviou {game}.";
    play_it_here: "Play it here?", "¿Jugar aquí?", "Jogar aqui?";
    not_now: "Not now", "Ahora no", "Agora não";
    it_no_longer_waits: "It no longer waits for an answer. Send it again to play it here.", "Ya no espera una respuesta. Envíalo otra vez para jugarlo aquí.", "Ele não espera mais uma resposta. Envie de novo para jogar aqui.";
    added_lately: "Added lately", "Añadidos hace poco a tus juegos", "Adicionado há pouco";
    your_library: "Your library", "Tu biblioteca", "Sua biblioteca";
    favourite: "Favourite", "Favorito", "Favorito";
    where_to_play: "Where to play", "Dónde jugar", "Onde jogar";
    favourites: "Favourites", "Favoritos", "Favoritos";
    games: "Games", "Juegos", "Jogos";
    the_server_gave_no_page_to: "The server gave no page to play {game} on.", "El servidor no dio ninguna página para jugar a {game}.", "O servidor não disse onde jogar {game}.";
    game_does_not_open_on_this: "{game} does not open on this television. Play it on a phone or a computer.", "{game} no se abre en esta TV. Juégalo en un teléfono o en un ordenador.", "{game} não abre nesta televisão. Jogue em um telefone ou computador.";
    links_and_videos_are_not_available: "Links and videos are not available on this television. Open it on a phone or a computer.", "Los enlaces y los vídeos no están disponibles en esta TV. Ábrelo en un teléfono o un ordenador.", "Links e vídeos não estão disponíveis nesta televisão. Abra em um telefone ou computador.";
    opening_the_video_in_app: "Opening the video in {app}.", "Abriendo el vídeo en {app}.", "Abrindo o vídeo no {app}.";
    opening_another_application: "Opening another application.", "Abriendo otra aplicación.", "Abrindo outro aplicativo.";
    no_application_on_this_television_opens: "No application on this television opens this.", "Ninguna aplicación de esta TV abre esto.", "Nenhum aplicativo desta televisão abre isto.";
    on_your_gaming_computers: "On your gaming computers", "En tus ordenadores de juegos", "Nos seus computadores de jogos";
    computer_free: "Free", "Libre", "Livre";
    computer_off: "Turned off", "Apagado", "Desligado";
    computer_waking: "Waking", "Encendiéndose", "Ligando";
    computer_in_use: "In use", "En uso", "Em uso";
    change_computer: "Change computer", "Cambiar de ordenador", "Trocar de computador";
    give_computer_back: "Give {computer} back", "Devolver {computer}", "Devolver {computer}";
    giving_computer_back: "Closing the game on {computer}…", "Cerrando el juego en {computer}…", "Fechando o jogo no {computer}…";
    computer_was_given_back: "{computer} is free.", "{computer} está libre.", "{computer} está livre.";
    computer_was_not_given_back: "{computer} could not be given back.", "No se pudo devolver {computer}.", "Não foi possível devolver {computer}.";
    game_is_no_longer_there: "No gaming computer has this game any more.", "Ningún ordenador de juegos tiene ya este juego.", "Nenhum computador de jogos tem mais este jogo.";
    pair_this_television_once: "If it asks for a PIN, pair this television once. The page of the game, on a phone or a computer, leads to the guide.", "Si pide un PIN, vincula esta TV una vez. La página del juego, en un teléfono o un ordenador, lleva a la guía.", "Se pedir um PIN, pareie esta televisão uma vez. A página do jogo, em um telefone ou computador, leva ao guia.";
    computer_is_ready: "{computer} is ready", "{computer} está listo", "{computer} está pronto";
    computer_woke_up: "{computer} woke up", "{computer} se encendió", "{computer} ligou";
    waiting_for_it_to_answer: "Waiting for it to answer", "Esperando a que responda", "Esperando ele responder";
    waking_computer: "Waking {computer}…", "Encendiendo {computer}…", "Ligando {computer}…";
    computer_is_off: "{computer} is off", "{computer} está apagado", "{computer} está desligado";
    this_television_may_not_wake_it: "This television may not wake it. Ask the administrator, or wake it from a device that may.", "Esta TV no puede encenderlo. Pídelo al administrador, o enciéndelo desde un dispositivo que pueda.", "Esta televisão não pode ligá-lo. Peça ao administrador, ou ligue-o por um aparelho que possa.";
    computer_did_not_wake_up: "{computer} did not wake up", "{computer} no se encendió", "{computer} não ligou";
    opening_app: "Opening {app}", "Abriendo {app}", "Abrindo {app}";
    app_was_opened: "{app} was opened", "{app} se abrió", "{app} foi aberto";
    choose_computer_and_your_game_there: "Choose {computer} and your game there.", "Elige allí {computer} y tu juego.", "Escolha {computer} e o seu jogo lá.";
    no_streaming_application_is_set_for: "No streaming application is set for this television.", "No hay ninguna aplicación de streaming configurada para esta TV.", "Nenhum aplicativo de streaming foi configurado para esta televisão.";
    app_is_not_installed_on_this: "{app} is not installed on this television.", "{app} no está instalado en esta TV.", "{app} não está instalado nesta televisão.";
    app_did_not_open: "{app} did not open. Open it from the television's own menu.", "{app} no se abrió. Ábrelo desde el menú de la TV.", "{app} não abriu. Abra pelo menu da própria TV.";
    return_stays_in_paapeos: "Return stays in paapeOS", "Volver se queda en paapeOS", "Voltar fica no paapeOS";
    it_did_not_answer_the_wake: "It did not answer the wake-up.", "No respondió al encendido.", "Não respondeu ao sinal para ligar.";
    sign_out_of_this_television: "Sign out of this television", "Salir de esta TV", "Sair desta TV";
    sign_out_of_this_television_too: "Sign out of this television?", "¿Salir de esta TV?", "Sair desta TV?";
    to_use_paapeos_here_again_somebody: "To use paapeOS here again, this television has to be approved again from a phone.", "Para usar paapeOS aquí otra vez, habrá que aprobar esta TV de nuevo desde un teléfono.", "Para usar o paapeOS aqui de novo, será preciso aprovar esta TV pelo celular.";
    stay: "Stay", "Quedarse", "Ficar";
    sign_out: "Sign out", "Salir", "Sair";
    signed_out: "This television is signed out.", "Esta TV cerró la sesión.", "Esta TV saiu do paapeOS.";
    signed_out_untold: "This television is signed out. The server did not answer: the session expires automatically.", "Esta TV cerró la sesión. El servidor no respondió: la sesión caduca automáticamente.", "Esta TV saiu. O servidor não respondeu: a sessão expira automaticamente.";
    opening: "Opening…", "Abriendo…", "Abrindo…";
    code: "en", "es", "pt";
    its_converter_does_not_answer: "Its converter is not answering", "Su conversor no responde", "O conversor dele não responde";
    chosen_on_input: "Chosen now, on {input}", "Elegida ahora, en {input}", "Escolhido, na entrada {input}";
    on_input: "On {input}", "En {input}", "Na entrada {input}";
    who_looks_after_chooses: "Ask the administrator", "Pídelo al administrador", "Peça ao administrador";
    looking_for_its_converter: "Looking whether its converter answers", "Viendo si su conversor responde", "Vendo se o conversor dele responde";
    choosing_console: "Choosing {console}…", "Eligiendo {console}…", "Escolhendo {console}…";
    loading_its_profile: "Loading its profile in the converter", "Cargando su perfil en el conversor", "Carregando o perfil dele no conversor";
    its_profile_is_loaded: "Its profile is loaded in the converter", "Su perfil está cargado en el conversor", "O perfil dele está carregado no conversor";
    console_is_ready: "{console} is ready", "{console} está lista", "{console} está pronto";
    choose_the_input: "Choose {input} with the television's remote.", "Elige {input} con el mando de la TV.", "Escolha {input} com o controle da TV.";
    console_was_not_chosen: "{console} was not chosen", "{console} no se eligió", "{console} não foi escolhido";
    consoles_are_chosen_by: "The administrator chooses the console.", "El administrador elige la consola.", "O administrador escolhe o console.";
    converter_is_silent: "Its converter is not answering. See whether it is switched on, and try again.", "Su conversor no responde. Mira si está encendido e inténtalo de nuevo.", "O conversor dele não responde. Veja se está ligado e tente de novo.";
    converter_is_busy: "The converter is making another change. Try again in a moment.", "El conversor está haciendo otro cambio. Inténtalo en un momento.", "O conversor está fazendo outra mudança. Tente de novo daqui a pouco.";
    too_many_changes: "Too many changes in a short time. Try again in a minute.", "Demasiados cambios en poco tiempo. Inténtalo en un minuto.", "Mudanças demais em pouco tempo. Tente de novo daqui a um minuto.";
    converter_did_not_do_it: "The converter did not make the change. Try again.", "El conversor no hizo el cambio. Inténtalo de nuevo.", "O conversor não fez a mudança. Tente de novo.";
    not_known_whether_chosen: "It is not known whether {console} was chosen", "No se sabe si se eligió {console}", "Não se sabe se {console} foi escolhido";
    go_back_to_see_which: "No answer came. Go back to see which one is chosen now.", "No llegó respuesta. Vuelve para ver cuál está elegida ahora.", "Não veio resposta. Volte para ver qual está escolhido agora.";
    it_goes_on_if_you_return: "If you go back, it continues.", "Si vuelves, continúa.", "Se você voltar, continua.";
    find_another_game: "Find another game by its name", "Busca otro juego por su nombre", "Buscar outro jogo pelo nome";
    no_games_here_yet: "There are no games and no computers here yet.", "Aquí todavía no hay juegos ni ordenadores.", "Ainda não há jogos nem computadores aqui.";
    return_word: "Return", "Volver", "Voltar";
    the_streaming_application: "the streaming application", "la aplicación de streaming", "o aplicativo de streaming";
    films: "Films", "Películas", "Filmes";
    tv_shows: "TV", "Series", "Séries";
    the_player_could_not_start_the: "The player could not start the film.", "El reproductor no pudo empezar la película.", "O player não conseguiu iniciar o filme.";
    the_film_stopped_the_television_could: "The film stopped: the television could not go on with it.", "La película se detuvo: la TV no pudo seguir con ella.", "O filme parou: a TV não conseguiu continuar.";
    back_10_s: "Back 10 s", "Atrás 10 s", "Voltar 10 s";
    pause_resume: "Pause / resume", "Pausa / seguir", "Pausar / continuar";
    on_30_s: "On 30 s", "Adelante 30 s", "Avançar 30 s";
    sound_and_subtitles: "Sound and subtitles", "Sonido y subtítulos", "Áudio e legendas";
    locale: "en-US", "es", "pt-BR";
    track: "Track", "Pista", "Faixa";
    sound: "Sound", "Audio", "Áudio";
    off: "Off", "Desactivados", "Desativar";
    playback_was_cancelled: "Playback was cancelled.", "Se canceló la reproducción.", "Reprodução cancelada.";
    this_browser_cannot_play_the_original: "This browser cannot play the original file.", "Este navegador no puede reproducir el archivo original.", "Este navegador não consegue reproduzir o arquivo original.";
    the_player_could_not_open_the: "The player could not open the film.", "El reproductor no pudo abrir la película.", "O player não conseguiu abrir o filme.";
    the_player_did_not_get_the: "The player did not get the film ready in time.", "El reproductor no preparó la película a tiempo.", "O player não preparou o filme a tempo.";
    the_player_could_not_get_the: "The player could not get the film ready.", "El reproductor no pudo preparar la película.", "O player não conseguiu preparar o filme.";
    home: "Home", "Inicio", "Início";
    library: "Library", "Biblioteca", "Biblioteca";
    search: "Search", "Buscar", "Buscar";
    this_television: "This television", "Esta TV", "Esta TV";
    the_house_is_not_answering_this: "The server is not answering. Showing the last data received.", "El servidor no responde. Se muestran los últimos datos recibidos.", "O servidor não está respondendo. Mostrando os últimos dados recebidos.";
    this_television_is_not_connected_to: "This television is not connected to a server yet.", "Esta TV todavía no está conectada a un servidor.", "Esta TV ainda não está ligada a um servidor.";
    whoever_looks_after_the_house_has: "The administrator has to install paapeOS here again, with the server's address.", "El administrador tiene que instalar paapeOS aquí otra vez, con la dirección del servidor.", "O administrador precisa instalar o paapeOS aqui de novo, com o endereço do servidor.";
    sign_in: "Sign in", "Iniciar sesión", "Entrar";
    sign_in_to_paapeos: "Sign in to paapeOS", "Entrar en paapeOS", "Entrar no paapeOS";
    getting_a_code: "Getting a code…", "Pidiendo un código…", "Buscando um código…";
    opening_the_library: "Opening the library…", "Abriendo la biblioteca…", "Abrindo a biblioteca…";
    waiting_for_a_code: "Waiting for a code", "Esperando un código", "Esperando um código";
    other_devices_are_signing_in_now: "Other devices are signing in now.", "Otros dispositivos están entrando ahora.", "Outros aparelhos estão entrando agora.";
    this_television_tries_again_in_one: "This television tries again in one minute.", "Esta TV lo intenta de nuevo en un minuto.", "Esta TV tenta de novo em um minuto.";
    not_signed_in_yet: "Not signed in yet", "Todavía no entró", "Ainda não entrou";
    the_house_did_not_accept_this: "The server did not accept this television.", "El servidor no aceptó esta TV.", "O servidor não aceitou esta TV.";
    press_return_again_to_leave_paapeos: "Press return again to leave paapeOS.", "Pulsa Volver otra vez para salir de paapeOS.", "Aperte Voltar de novo para sair do paapeOS.";
    use_the_televisions_home_key_to: "Use the television's home key to leave paapeOS.", "Usa la tecla de inicio de la TV para salir de paapeOS.", "Use a tecla de início da TV para sair do paapeOS.";
    no_answer_detail: "The server gave no answer this application may read: it is off, or this device does not take its certificate.", "El servidor no dio ninguna respuesta que esta aplicación pueda leer: está apagado, o este dispositivo no acepta su certificado.", "O servidor não deu uma resposta que este aplicativo possa ler: está desligado, ou este aparelho não aceita o certificado dele.";
    server_answered: "The server answered {status}.", "El servidor respondió {status}.", "O servidor respondeu {status}.";
    play_glyph: "▶  Play", "▶  Ver", "▶  Assistir";
    request_all_seasons: "Request all seasons", "Pedir todas las temporadas", "Pedir todas as temporadas";
    request_film: "Request film", "Pedir película", "Pedir filme";
    cancel: "Cancel", "Cancelar", "Cancelar";
    no_more_information: "No more information.", "No hay más información.", "Sem outros detalhes.";
    back: "Back", "Volver", "Voltar";
    title: "Title", "Título", "Título";
    type_a_title: "Type a title", "Escribe un título", "Digite um título";
    type_at_least_two_characters: "Type at least two characters.", "Escribe al menos dos letras.", "Digite ao menos duas letras.";
    titles_cannot_be_asked_for_in: "Titles cannot be requested from this server yet.", "En este servidor todavía no se pueden pedir títulos.", "Ainda não é possível pedir títulos neste servidor.";
    sending_request: "Sending request…", "Enviando el pedido…", "Enviando pedido…";
    requested: "Requested", "Pedido registrado", "Pedido registrado";
    already_in_library: "Already in library", "Ya está en la biblioteca", "Já está na biblioteca";
    partially_available: "Partially available", "Disponible en parte", "Disponível em parte";
    it_is_not_known_whether_the: "It is not known whether the request arrived. Search for the title again before asking.", "No se sabe si el pedido llegó. Busca el título otra vez antes de pedirlo.", "Não se sabe se o pedido chegou. Busque o título de novo antes de pedir.";
    watch_in_paapeos: "▶  Watch in paapeOS", "▶  Ver en paapeOS", "▶  Assistir no paapeOS";
    back_to_the_title: "Back to the title", "Volver al título", "Voltar ao título";
    return_cancels_and_stays_in_paapeos: "Return cancels and stays in paapeOS", "Volver cancela y se queda en paapeOS", "Voltar cancela e fica no paapeOS";
    getting_the_film_ready: "Getting the film ready…", "Preparando la película…", "Preparando o filme…";
    opening_application: "Opening {application}", "Abriendo {application}", "Abrindo o {application}";
    starting: "Starting", "Empezando", "Começando";
    application_opened: "{application} opened", "{application} abierto", "{application} aberto";
    report: "Report", "Informar", "Relatar";
    retry: "Try again", "Intentar de nuevo", "Tentar de novo";
    send: "Send", "Enviar", "Enviar";
    discard: "Do not send", "No enviar", "Não enviar";
    code_line: "Code {code}, at {time}.", "Código {code}, a las {time}.", "Código {code}, às {time}.";
    sending: "Sending…", "Enviando…", "Enviando…";
    sent: "Sent to your server.", "Enviado a tu servidor.", "Enviado ao seu servidor.";
    not_taken: "This server does not take reports yet.", "Este servidor todavía no recibe informes.", "Este servidor ainda não recebe relatos.";
    not_sent: "It was not sent. The report is kept for the next time the application starts.", "No se envió. El informe se guarda para la próxima vez que se abra la aplicación.", "Não foi enviado. O relato fica guardado para a próxima vez que o aplicativo abrir.";
    preview: "What will be sent", "Lo que se enviará", "O que será enviado";
    waiting_report: "A report is waiting to be sent", "Hay un informe por enviar", "Há um relato para enviar";
    line_application: "Application", "Aplicación", "Aplicativo";
    line_system: "System", "Sistema", "Sistema";
    line_place: "Place", "Lugar", "Lugar";
    line_code: "Code", "Código", "Código";
    line_time: "Time", "Hora", "Hora";
    line_steps: "Steps", "Pasos", "Passos";
    service_media: "the media server", "el servidor multimedia", "o servidor de mídia";
    service_requests: "the request service", "el servicio de pedidos", "o serviço de pedidos";
    service_games: "the game library", "la biblioteca de juegos", "a biblioteca de jogos";
    service_other: "a service", "un servicio", "um serviço";
    unreachable_title: "The server is not answering.", "El servidor no responde.", "O servidor não está respondendo.";
    unreachable_text: "It may be turned off or restarting, or this device may be off the network. It is tried again automatically.", "Puede estar apagado o reiniciándose, o este dispositivo puede estar sin red. Se vuelve a intentar automáticamente.", "Ele pode estar desligado ou reiniciando, ou este aparelho pode estar sem rede. Há novas tentativas automáticas.";
    certificate_title: "This television does not recognise the server's certificate.", "Esta TV no reconoce el certificado del servidor.", "Esta televisão não reconhece o certificado do servidor.";
    certificate_text: "It may have changed or expired, or the date of this television is wrong. If it goes on, the administrator has to install paapeOS here again. It is tried again automatically.", "Puede haber cambiado o caducado, o la fecha de esta TV está mal. Si sigue así, el administrador tiene que instalar paapeOS aquí de nuevo. Se vuelve a intentar automáticamente.", "Ele pode ter mudado ou vencido, ou a data desta televisão está errada. Se continuar, o administrador precisa instalar o paapeOS aqui de novo. Há novas tentativas automáticas.";
    slow_title: "The answer is taking too long.", "La respuesta está tardando demasiado.", "A resposta está demorando demais.";
    slow_text: "The server may be busy. It is tried again automatically.", "El servidor puede estar ocupado. Se vuelve a intentar automáticamente.", "O servidor pode estar ocupado. Há novas tentativas automáticas.";
    session_title: "This device has to sign in again.", "Este dispositivo tiene que iniciar sesión de nuevo.", "Este aparelho precisa entrar de novo.";
    session_text: "Your session ended. Sign in and you can go on from here.", "Tu sesión terminó. Inicia sesión y podrás seguir desde aquí.", "Sua sessão terminou. Entre e você pode continuar daqui.";
    refused_title: "You are not allowed to open this.", "No tienes permiso para abrir esto.", "Você não tem permissão para abrir isto.";
    refused_text: "The administrator can give you access.", "El administrador puede darte acceso.", "O administrador pode dar acesso a você.";
    missing_title: "This is not here any more.", "Esto ya no está aquí.", "Isto não está mais aqui.";
    missing_text: "It may have been moved or removed.", "Puede que se haya movido o eliminado.", "Pode ter sido movido ou removido.";
    service_down_title: "{service} is not answering paapeOS.", "{service} no responde a paapeOS.", "{service} não está respondendo ao paapeOS.";
    service_down_text: "paapeOS is working, but {service} may be stopped or restarting. It is tried again automatically.", "paapeOS funciona, pero {service} puede haberse detenido o estar reiniciándose. Se vuelve a intentar automáticamente.", "O paapeOS está funcionando, mas {service} pode ter parado ou estar reiniciando. Há novas tentativas automáticas.";
    unreadable_title: "paapeOS answered something this application does not understand.", "paapeOS respondió algo que esta aplicación no entiende.", "O paapeOS respondeu algo que este aplicativo não entende.";
    unreadable_text: "One of the two may need an update.", "Puede que uno de los dos necesite una actualización.", "Um dos dois pode precisar de uma atualização.";
    inside_title: "paapeOS failed internally.", "Error interno de paapeOS.", "Erro interno do paapeOS.";
    inside_text: "Nothing you did caused it. Try again in a moment.", "No lo causaste tú. Inténtalo de nuevo en un momento.", "Não foi causado por você. Tente de novo em um instante.";
    watch_waiting: "Opening {application} on this television…", "Abriendo {application} en esta TV…", "Abrindo o {application} nesta televisão…";
    watch_playing: "It is playing in {application}.", "Se está viendo en {application}.", "Está passando no {application}.";
    on_the_television: "On the television: {player}", "En la televisión: {player}", "Na televisão: {player}";
    not_this_television: "It is not this television", "No es esta TV", "Não é esta TV";
    which_tv: "Which TV are you at?", "¿En qué TV estás?", "Em qual TV você está?";
    choose_the_one_in_front: "{application} shows {n} TVs. Choose the one in front of you: paapeOS will try to open the title on it.", "{application} muestra {n} TV. Elige la que tienes delante: paapeOS intentará abrir el título en ella.", "O {application} mostra {n} TVs. Escolha a que está na sua frente: o paapeOS tenta abrir o título nela.";
    none_of_these: "None of these", "Ninguna de estas", "Nenhuma delas";
    is_it_this_tv: "Is {player} this TV?", "¿{player} es esta TV?", "{player} é esta TV?";
    yes: "Yes", "Sí", "Sim";
    no: "No", "No", "Não";
    the_film_did_not_start: "The film did not start", "La película no empezó", "O filme não começou";
    the_episode_did_not_start: "The episode did not start", "El episodio no empezó", "O episódio não começou";
    choose_the_film_there: "Open {application} and choose the film there:", "Abre {application} y elige la película allí:", "Abra o {application} e escolha o filme lá:";
    choose_the_episode_there: "Open {application} and choose the episode there:", "Abre {application} y elige el episodio allí:", "Abra o {application} e escolha o episódio lá:";
    stopped_at: "Stopped at {point}", "Se detuvo en {point}", "Parou em {point}";
    open_the_application: "Open {application}", "Abrir {application}", "Abrir o {application}";
    watch_refused: "{application} refused the title: choose it there.", "{application} rechazó el título: elígelo allí.", "O {application} recusou o título: escolha-o nele.";
    watch_unreachable: "The media server could not be asked: choose the title in {application}.", "No se pudo pedir al servidor multimedia: elige el título en {application}.", "Não foi possível pedir ao servidor de mídia: escolha o título no {application}.";
    refused_at_once: "{application} refused the title.", "{application} rechazó el título.", "O {application} recusou o título.";
    refused_unreachable: "The media server could not be asked for {application}.", "No se pudo pedir {application} al servidor multimedia.", "Não foi possível pedir o {application} ao servidor de mídia.";
    here_not_offered: "This server cannot hand a film to another application yet: playing here.", "Este servidor todavía no pasa películas a otra aplicación: se reproduce aquí.", "Este servidor ainda não passa filmes a outro aplicativo: reproduzindo aqui.";
    here_no_application: "There is no application for this television: playing here.", "No hay ninguna aplicación para esta TV: se reproduce aquí.", "Não há aplicativo para esta televisão: reproduzindo aqui.";
    here_not_installed: "{application} is not installed on this television: playing here.", "{application} no está instalado en esta TV: se reproduce aquí.", "O {application} não está instalado nesta televisão: reproduzindo aqui.";
    here_not_opened: "{application} did not open on this television: playing here.", "{application} no se abrió en esta TV: se reproduce aquí.", "O {application} não abriu nesta televisão: reproduzindo aqui.";
    own_language: "English", "Español", "Português";
    lang_pt: "Portuguese", "Portugués", "Português";
    lang_pb: "Portuguese (Brazil)", "Portugués (Brasil)", "Português (Brasil)";
    lang_en: "English language", "Inglés", "Inglês";
    lang_es: "Spanish", "Español", "Espanhol";
    lang_fr: "French", "Francés", "Francês";
    lang_de: "German", "Alemán", "Alemão";
    lang_it: "Italian", "Italiano", "Italiano";
    lang_ja: "Japanese", "Japonés", "Japonês";
    nothing_is_open_to_you: "Nothing here is open to you yet.", "Aquí todavía no hay nada abierto para ti.", "Nada aqui está aberto para você ainda.";
    can_be_changed_in_settings: "The administrator can change that in the settings of paapeOS, on a phone or a computer.", "El administrador puede cambiarlo en los ajustes de paapeOS, en un teléfono o un ordenador.", "O administrador pode mudar isso nos ajustes do paapeOS, em um celular ou computador.";
    can_add_a_media_server: "The administrator can add a media server in the settings of paapeOS, on a phone or a computer.", "El administrador puede añadir un servidor multimedia en los ajustes de paapeOS, en un teléfono o un ordenador.", "O administrador pode adicionar um servidor de mídia nos ajustes do paapeOS, em um celular ou computador.";
    download_went_wrong: "the download failed.", "la descarga falló.", "o download falhou.";
    not_found_yet: "it was not found yet.", "todavía no se encontró.", "ainda não foi encontrado.";
    ask_why: "Ask the administrator why.", "Pregunta el motivo al administrador.", "Pergunte o motivo ao administrador.";
    wait_or_ask: "You can wait, or ask the administrator.", "Puedes esperar o avisar al administrador.", "Você pode esperar ou falar com o administrador.";
    check_the_name: "Check how the title is spelled.", "Comprueba cómo se escribe el título.", "Confira como o título é escrito.";
    nobody_signed_in: "Nobody is signed in on this television", "Nadie entró en esta TV", "Ninguém entrou nesta TV";
    insecure_house: "This television was set up without the server's secure address. The administrator has to install paapeOS here again.", "Esta TV se preparó sin la dirección segura del servidor. El administrador tiene que instalar paapeOS aquí otra vez.", "Esta TV foi preparada sem o endereço seguro do servidor. O administrador precisa instalar o paapeOS aqui de novo.";
    install_to_watch: "{application} is not installed on this television. Install it from the television's store to watch.", "{application} no está instalado en esta TV. Instálalo desde la tienda de la TV para ver.", "O {application} não está instalado nesta TV. Instale pela loja da TV para assistir.";
    open_it_yourself: "{application} did not open. Open it from the television's own menu and choose the title there.", "{application} no se abrió. Ábrelo desde el menú de la TV y elige el título allí.", "O {application} não abriu. Abra pelo menu da própria TV e escolha o título nele.";
    house_cannot_open_films: "This server cannot open films on this television yet. The administrator can update paapeOS.", "Este servidor todavía no puede abrir películas en esta TV. El administrador puede actualizar paapeOS.", "Este servidor ainda não consegue abrir filmes nesta TV. O administrador pode atualizar o paapeOS.";
    plays_only_there: "This plays only in {application}, which this television does not have. Watch it on a phone or a computer.", "Esto solo se reproduce en {application}, que esta TV no tiene. Míralo en un teléfono o un ordenador.", "Isto só passa no {application}, que esta TV não tem. Assista em um celular ou computador.";
    does_not_play_here_yet: "This does not play on this television yet. Watch it on a phone or a computer.", "Esto todavía no se reproduce en esta TV. Míralo en un teléfono o un ordenador.", "Isto ainda não passa nesta TV. Assista em um celular ou computador.";
    could_not_do_that: "The television could not do that now.", "La TV no pudo hacer eso ahora.", "A TV não conseguiu fazer isso agora.";
    get_a_new_code: "Get a new code", "Pedir otro código", "Pedir outro código";
    sign_in_to_ask: "Sign in to request titles: see This television.", "Para pedir títulos, inicia sesión: mira en Esta TV.", "Para pedir títulos, entre: veja em Esta TV.";
    to_ask_for: "To ask for", "Para pedir", "Para pedir";
    where_is_your_house: "Server address", "Dirección del servidor", "Endereço do servidor";
    write_the_address: "Write the address you open paapeOS at, such as paapeos.example.org, and choose Connect.", "Escribe la dirección con la que abres paapeOS, como paapeos.example.org, y elige Conectar.", "Escreva o endereço em que você abre o paapeOS, como paapeos.example.org, e escolha Conectar.";
    that_is_no_address: "That is not an address. One looks like https://paapeos.example.org, with nothing after the name.", "Eso no es una dirección. Una es como https://paapeos.example.org, sin nada después del nombre.", "Isso não é um endereço. Um deles é assim: https://paapeos.example.org, sem nada depois do nome.";
    nothing_answers_there: "Nothing answers at {address}. Check each letter, and that the server is on.", "Nada responde en {address}. Revisa cada letra, y que el servidor esté encendido.", "Nada responde em {address}. Confira cada letra, e se o servidor está ligado.";
    that_is_not_paapeos: "Something answers at {address}, but it is not paapeOS.", "Algo responde en {address}, pero no es paapeOS.", "Algo responde em {address}, mas não é o paapeOS.";
    the_address_can_come_inside: "The administrator can also build this application with the address already in it, with {command}.", "El administrador también puede generar esta aplicación con la dirección ya incluida, con {command}.", "O administrador também pode gerar este aplicativo com o endereço já incluído, com {command}.";
    only_a_public_certificate: "On this television, an address written here works only over https and with a public certificate. A server that signs its own needs the application made for it.", "En esta TV, una dirección escrita aquí funciona solo con https y un certificado público. Un servidor que firma los suyos necesita la aplicación generada para él.", "Nesta TV, um endereço escrito aqui só funciona com https e um certificado público. Um servidor que assina os próprios precisa do aplicativo feito para ele.";
    connect: "Connect", "Conectar", "Conectar";
    looking_for_the_house: "Looking for the server...", "Buscando el servidor...", "Procurando o servidor...";
    change_the_address: "Change the server address", "Cambiar la dirección del servidor", "Mudar o endereço do servidor";
    see_the_results: "See the results", "Ver resultados", "Ver resultados";
    every_season_is_asked: "The request includes every season. Follow it in Requests.", "El pedido incluye todas las temporadas. Síguelo en Pedidos.", "O pedido inclui todas as temporadas. Acompanhe em Pedidos.";
    seasons: "Seasons", "Temporadas", "Temporadas";
    every_season: "Every season", "Todas las temporadas", "Todas as temporadas";
    seasons_n: "Seasons {n}", "Temporadas {n}", "Temporadas {n}";
    house_has: "In the library: {n}", "En la biblioteca: {n}", "Na biblioteca: {n}";
    house_has_part: "Partly in the library: {n}", "En la biblioteca en parte: {n}", "Na biblioteca em parte: {n}";
    already_asked_for: "Already asked for: {n}", "Ya se pidió: {n}", "Já foi pedido: {n}";
    nothing_left_to_ask: "There is nothing left to ask for: all of it is in the library or on its way.", "No queda nada por pedir: todo está en la biblioteca o en camino.", "Não falta pedir nada: tudo está na biblioteca ou a caminho.";
    choose_a_season: "Choose at least one season.", "Elige al menos una temporada.", "Escolha ao menos uma temporada.";
    other_seasons: "Ask for other seasons", "Pedir otras temporadas", "Pedir outras temporadas";
    subtitle: "Subtitle", "Subtítulo", "Legenda";
    release_on: "Release: {date}", "Estreno: {date}", "Estreia: {date}";
    next_episode_on: "Next episode: {date}", "Próximo episodio: {date}", "Próximo episódio: {date}";
    watch_what_is_ready: "Watch what is ready", "Ver lo que ya está", "Assistir os prontos";
    subtitle_wanted: "with a subtitle in {language}", "con subtítulo en {language}", "com legenda em {language}";
    subtitle_searching: "searching for the subtitle in {language}", "buscando el subtítulo en {language}", "procurando a legenda em {language}";
    subtitle_there: "the subtitle in {language} is there", "el subtítulo en {language} ya está", "a legenda em {language} já está lá";
    subtitle_not_found: "no subtitle in {language} for all of it", "sin subtítulo en {language} para todo", "sem legenda em {language} para tudo";
    subtitle_failed: "the subtitle in {language} could not be searched for", "no se pudo buscar el subtítulo en {language}", "não foi possível procurar a legenda em {language}";
    cancel_the_request: "Cancel the request", "Cancelar el pedido", "Cancelar o pedido";
    cancel_this_request: "Cancel this request? What was already downloaded is not deleted.", "¿Cancelar este pedido? Lo que ya se descargó no se borra.", "Cancelar este pedido? O que já foi baixado não é apagado.";
    cancelling: "Cancelling…", "Cancelando…", "Cancelando…";
    request_cancelled: "Request cancelled. What was already downloaded was not deleted, and the title may still arrive if a media manager was already told of it.", "Pedido cancelado. Lo que ya se descargó no se borró, y el título aún puede llegar si un gestor de medios ya lo estaba buscando.", "Pedido cancelado. O que já foi baixado não foi apagado, e o título ainda pode chegar se um gerenciador de mídia já o estava procurando.";
    too_late_to_cancel: "It is too late to cancel: part of it arrived, or it was refused.", "Ya no se puede cancelar: una parte llegó, o fue rechazado.", "Não dá mais para cancelar: uma parte chegou, ou ele foi recusado.";
    request_not_there: "This request is not there any more.", "Este pedido ya no está.", "Este pedido não está mais lá.";
    cancel_not_known: "It is not known whether it was cancelled. Look at it in Requests.", "No se sabe si se canceló. Míralo en Pedidos.", "Não se sabe se foi cancelado. Veja em Pedidos.";
    follow_it_in_requests: "Follow it in Requests.", "Síguelo en Pedidos.", "Acompanhe em Pedidos.";
    you_cannot_ask_here: "You cannot request titles here. Talk to the administrator.", "Aquí no puedes pedir títulos. Habla con el administrador.", "Você não pode pedir títulos aqui. Fale com o administrador.";
    you_may_not_ask: "You are not allowed to ask for titles here.", "No tienes permiso para pedir títulos aquí.", "Você não tem permissão para pedir títulos aqui.";
    wait_and_ask_again: "Wait a moment and ask again.", "Espera un momento y pide de nuevo.", "Espere um momento e peça de novo.";
    nothing_with_that_name: "Nothing was found with that name.", "No se encontró nada con ese nombre.", "Nada foi encontrado com esse nome.";
    sign_in_on_this_tv: "Sign in on this TV", "Entrar en esta TV", "Entrar nesta TV";
    point_a_phone_camera: "Point a phone's camera at the code.", "Apunta la cámara del teléfono al código.", "Aponte a câmera do celular para o código.";
    or_open_on_the_phone: "Or open on the phone", "O abre en el teléfono", "Ou abra no celular";
    open_on_a_phone: "Open on a phone", "Abre en un teléfono", "Abra no celular";
    and_type: "and type", "y escribe", "e digite";
    good_for_minutes: "Good for {n} more minutes. Approve on the phone and the TV signs in automatically.", "Vale {n} minutos más. Apruébalo en el teléfono y la TV entra automáticamente.", "Vale por mais {n} minutos. Aprove no celular e a TV entra automaticamente.";
    good_for_one_minute: "Good for 1 more minute. Approve on the phone and the TV signs in automatically.", "Vale 1 minuto más. Apruébalo en el teléfono y la TV entra automáticamente.", "Vale por mais 1 minuto. Aprove no celular e a TV entra automaticamente.";
    to_leave_press_twice: "To leave, press Return twice.", "Para salir, pulsa Volver dos veces.", "Para sair, aperte Voltar duas vezes.";
    the_code_expired_press_ok: "The code expired. Press OK to see another.", "El código venció. Pulsa OK para ver otro.", "O código venceu. Aperte OK para ver outro.";
    refused_on_the_phone_press_ok: "The request was refused on the phone. Press OK to try again.", "El pedido fue rechazado en el teléfono. Pulsa OK para intentarlo de nuevo.", "O pedido foi recusado no celular. Aperte OK para tentar de novo.";
    television_model: "Television {model}", "Televisor {model}", "Televisão {model}";
    television: "Television", "Televisor", "Televisão";
    who_is_signed_in: "Who is signed in on this TV", "Quién entró en esta TV", "Quem entrou nesta TV";
    looks_after_the_house: "Operator", "Operador", "Operador";
    lives_in_the_house: "Member", "Miembro", "Membro";
    only_watches_along: "Viewer", "Lector", "Leitor";
    this_tv_is_called: "Name of this TV: {name}", "Nombre de esta TV: {name}", "Nome desta TV: {name}";
    try_again_or_turn_it_on: "Try again, or turn it on by hand.", "Inténtalo de nuevo o enciéndelo a mano.", "Tente de novo ou ligue-o manualmente.";
}

/// The sentences of a language.
///
/// # Examples
///
/// ```
/// use paapeos_core::presentation::i18n::Lang;
/// use paapeos_tv::words::words;
///
/// assert_eq!(words(Lang::Pt).home, "Início");
/// ```
#[must_use]
pub const fn words(lang: Lang) -> Tr {
    match lang {
        Lang::Es => &ES,
        Lang::Pt => &PT,
        _ => &EN,
    }
}

/// The language of a tag such as `pt-BR` or `es-419`; English when it names
/// none that paapeOS speaks.
#[must_use]
pub fn lang(tag: &str) -> Lang {
    Lang::parse(tag).unwrap_or(Lang::En)
}

/// The language the application speaks: the package's setting when it names
/// one paapeOS speaks, else the television's own, else English.
///
/// # Examples
///
/// ```
/// use paapeos_core::presentation::i18n::Lang;
/// use paapeos_tv::words::choose;
///
/// assert_eq!(choose(Some("pt"), Some("es-ES")), Lang::Pt);
/// assert_eq!(choose(None, Some("es-ES")), Lang::Es);
/// assert_eq!(choose(None, Some("de-DE")), Lang::En);
/// ```
#[must_use]
pub fn choose(package: Option<&str>, television: Option<&str>) -> Lang {
    [package, television]
        .into_iter()
        .flatten()
        .find_map(Lang::parse)
        .unwrap_or(Lang::En)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn a_tag_names_its_language_and_anything_else_is_english() {
        assert_eq!(lang("pt-BR"), Lang::Pt);
        assert_eq!(lang("es-ES"), Lang::Es);
        assert_eq!(lang("es-419"), Lang::Es);
        for other in ["en", "en-GB", "de", "", "*"] {
            assert_eq!(lang(other), Lang::En, "{other}");
        }
    }

    #[test]
    fn the_package_s_language_wins_over_the_television_s() {
        assert_eq!(choose(Some("es"), Some("pt-BR")), Lang::Es);
        assert_eq!(choose(Some("en"), Some("pt-BR")), Lang::En);
        assert_eq!(choose(None, Some("pt-BR")), Lang::Pt);
        assert_eq!(choose(Some("tlh"), Some("pt-BR")), Lang::Pt);
        assert_eq!(choose(None, None), Lang::En);
    }

    #[test]
    fn every_sentence_is_in_three_languages_and_said_once_in_english() {
        let mut english = HashSet::new();
        for (name, sentences) in ALL {
            for sentence in sentences {
                assert!(!sentence.trim().is_empty(), "{name}");
            }
            assert!(english.insert(sentences[0]), "{name}: {}", sentences[0]);
            // What is put into a sentence is put into all three.
            let holes = |sentence: &str| {
                let mut holes: Vec<String> = sentence
                    .split('{')
                    .skip(1)
                    .filter_map(|rest| rest.split_once('}'))
                    .map(|(hole, _)| hole.to_owned())
                    .collect();
                holes.sort_unstable();
                holes
            };
            let [en, es, pt] = sentences.map(holes);
            assert!(en == es && en == pt, "{name}: {sentences:?}");
        }
    }

    #[test]
    fn the_sentences_speak_as_a_system_does() {
        const HOUSE_WORDS: [&str; 8] = [
            "house",
            "houses",
            "household",
            "households",
            "casa",
            "casas",
            "hogar",
            "hogares",
        ];
        for (name, sentences) in ALL {
            for sentence in sentences {
                assert!(!sentence.ends_with('!'), "{name}: {sentence}");
                let says_house = sentence
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|word| HOUSE_WORDS.contains(&word.to_lowercase().as_str()));
                assert!(!says_house, "{name}: {sentence}");
            }
        }
    }

    /// What the half that runs in the television shows comes from the table:
    /// none of its files gives a message, the line of hints or a title a
    /// sentence of its own. The diagnosis page is for who develops the
    /// application, and says English.
    #[test]
    fn no_drawing_file_shows_a_sentence_from_outside_the_table() {
        const DRAWING: [(&str, &str); 16] = [
            ("consoles", include_str!("web/consoles.rs")),
            ("detail", include_str!("web/detail.rs")),
            ("failure", include_str!("web/failure.rs")),
            ("follow", include_str!("web/follow.rs")),
            ("games", include_str!("web/games.rs")),
            ("home", include_str!("web/home.rs")),
            ("house", include_str!("web/house.rs")),
            ("js", include_str!("web/js.rs")),
            ("media", include_str!("web/media.rs")),
            ("mod", include_str!("web/mod.rs")),
            ("net", include_str!("web/net.rs")),
            ("pictures", include_str!("web/pictures.rs")),
            ("requests", include_str!("web/requests.rs")),
            ("sent", include_str!("web/sent.rs")),
            ("this_tv", include_str!("web/this_tv.rs")),
            ("watch", include_str!("web/watch.rs")),
        ];
        // Where a sentence reaches the screen.
        const SHOWN: [&str; 7] = [
            "message(",
            "say(",
            "title =",
            "wait(",
            "Act::Say(",
            "set_text_content(Some(",
            "Band::Heading(",
        ];
        for (file, source) in DRAWING {
            // The diagnosis page's own lines.
            let source: String = source
                .replace('\r', "")
                .replace("app.title = \"Diagnosis\".to_owned();", "")
                .replace("app.say(\"Up and down move.", "");
            for shown in SHOWN {
                for after in source.split(shown).skip(1) {
                    // The arguments, as far as the statement goes.
                    let rest = after.split(';').next().unwrap_or_default();
                    for (at, piece) in rest.split('"').enumerate() {
                        let said = at % 2 == 1
                            && piece.split_whitespace().count() > 1
                            && piece.chars().any(char::is_alphabetic);
                        assert!(!said, "{file}: {shown} {piece:?}");
                    }
                }
            }
        }
    }
}
