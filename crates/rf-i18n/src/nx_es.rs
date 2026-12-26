//! nx: Spanish for the texts upstream added and has not put into its own Spanish yet (without it they show in English). Upstream's
//! files are not touched: `scripts/` writes them anew. Once upstream has a text of its own, that one is shown and the test below asks for the
//! line here to go. Not listed: the texts of what Nitro leaves out (its Dock, desktop, updates, What's new: rf-app nx_product.rs).

/// The Turkish source text (the key, as in i18n_en.rs) and its Spanish.
const ES: &[(&str, &str)] = &[
    (
        "Total Commander tuşlarında oklar işaretleri kaldırsın",
        "Las flechas quitan las marcas (teclas de Total Commander)",
    ),
    (
        "Ctrl basılı değilken oklar, Home/End ve Page Up/Down imleci taşırken tüm işaretleri ve seçimi kaldırır. Ctrl ile imleç işaretlere dokunmadan gider, Shift seçimi genişletir; Insert, Boşluk ve * işaretlemeye devam eder. Total Commander tuşları açıkken çalışır.",
        "Sin Ctrl, las flechas, Inicio/Fin y Re Pág/Av Pág quitan todas las marcas y la selección al mover el cursor. Con Ctrl, el cursor se mueve y las marcas quedan; Shift extiende la selección; Insert, Espacio y * siguen marcando. Funciona mientras las teclas de Total Commander estén activadas.",
    ),
    (
        "Bulut kotası için Google One’a bakın",
        "Consulta el espacio en la nube en Google One",
    ),
    (
        "Liste gruplara ayrılınca araç çubuğunun sağında görünür",
        "Aparece a la derecha de la barra cuando la lista está en grupos",
    ),
    (
        "Sağdan sola yerleşim yeni: bazı yerler henüz soldan sağa okunabilir.",
        "El diseño de derecha a izquierda es nuevo: algunas partes todavía pueden leerse de izquierda a derecha.",
    ),
    (
        "Win+. ile rustyfiles emoji panelini aç",
        "Abre el panel de emojis de rustyfiles con Win+.",
    ),
    (
        "rustyfiles çalışırken Dosya Gezgini ile birlikte de kullanabilirsiniz. Pano geçmişini açmaz.",
        "Funciona mientras rustyfiles está en ejecución, también junto al Explorador de archivos. No activa el historial del portapapeles.",
    ),
    ("Yüzler ve duygular", "Caras y emociones"),
    ("İnsanlar ve vücut", "Personas y cuerpo"),
    ("Hayvanlar ve doğa", "Animales y naturaleza"),
    ("Yiyecek ve içecek", "Comida y bebida"),
    ("Seyahat ve yerler", "Viajes y lugares"),
    ("Etkinlikler", "Actividades"),
    ("Nesneler", "Objetos"),
    ("Simgeler", "Símbolos"),
    ("Bayraklar", "Banderas"),
    (
        "Win+V ile rustyfiles pano geçmişini aç",
        "Abre el historial del portapapeles de rustyfiles con Win+V",
    ),
    (
        "rustyfiles çalışırken kopyaladıklarınızı yalnızca bellekte tutar. Kapatınca geçmiş silinir. rustyfiles kabuğunda Windows tuşunun Başlat’ı açması gerekir.",
        "Guarda las copias en memoria mientras rustyfiles está en ejecución. Al desactivarlo, el historial se borra. En el modo shell, la tecla de Windows debe abrir Inicio.",
    ),
    ("Kaomoji", "Kaomoji"),
    ("Semboller", "Símbolos"),
    ("Pano", "Portapapeles"),
    ("Mutlu", "Feliz"),
    ("Sevgi", "Amor"),
    ("Üzgün", "Triste"),
    ("Kızgın", "Enojado"),
    ("Şaşkın", "Sorprendido"),
    ("Hayvanlar", "Animales"),
    ("Noktalama", "Puntuación"),
    ("Matematik", "Matemáticas"),
    ("Oklar", "Flechas"),
    ("Para birimleri", "Monedas"),
    ("Yunan harfleri", "Letras griegas"),
    ("Şekiller", "Formas"),
    ("Emoji yükleniyor…", "Cargando emojis…"),
    ("Emoji kullanılamıyor", "Emojis no disponibles"),
    (
        "Pano geçmişi kapalı",
        "Historial del portapapeles desactivado",
    ),
    (
        "Kopyaladıklarınızı burada görmek için Ayarlar’dan pano geçmişini açın.",
        "Activa el historial del portapapeles en Ajustes para ver aquí lo que copias.",
    ),
    (
        "Pano geçmişi kullanılamıyor",
        "Historial del portapapeles no disponible",
    ),
    (
        "Windows tuşuyla rustyfiles Başlat menüsünü açmayı etkinleştirin.",
        "Configura la tecla de Windows para abrir el menú Inicio de rustyfiles.",
    ),
    (
        "Pano geçmişi başlatılamadı",
        "No se pudo iniciar el historial del portapapeles",
    ),
    ("Yeniden deneyin.", "Inténtalo de nuevo."),
    (
        "Metin, dosya veya resim kopyalamak için Ctrl+C’ye basın.",
        "Presiona Ctrl+C para copiar texto, archivos o una imagen.",
    ),
    (
        "Pano geçmişi yükleniyor…",
        "Cargando historial del portapapeles…",
    ),
    ("Sabitlenenler kalır", "Los elementos fijados se quedan"),
    ("Ayarları aç", "Abrir ajustes"),
    ("Resim", "Imagen"),
    ("Emoji", "Emoji"),
    ("Emoji ara", "Buscar emoji"),
    (
        "Son kullanılan emojileri temizle",
        "Borrar emojis recientes",
    ),
    ("Cilt tonu", "Tono de piel"),
    ("Açık cilt tonu", "Tono de piel claro"),
    ("Orta açık cilt tonu", "Tono de piel medio claro"),
    ("Orta cilt tonu", "Tono de piel medio"),
    ("Orta koyu cilt tonu", "Tono de piel medio oscuro"),
    ("Koyu cilt tonu", "Tono de piel oscuro"),
    (
        "Doğrudan yazın veya İngilizce arayın",
        "Escribe directamente o busca en inglés",
    ),
    ("Emoji aramasını temizle", "Borrar búsqueda de emoji"),
    ("Emoji aranıyor…", "Buscando emoji…"),
    ("Emoji bulunamadı", "No se encontró ningún emoji"),
    (
        "Daha kısa bir sözcük veya İngilizce deneyin.",
        "Prueba con una palabra más corta o busca en inglés.",
    ),
    ("Esc ile temizle", "Esc para borrar"),
    ("Simge durumuna küçült", "Minimizar"),
    ("Ekranı kapla", "Maximizar"),
    (
        "inalterm'de yönetici olarak aç",
        "Abrir en inalterm como administrador",
    ),
    (
        "\"Öğe yolunu kopyala\" kapalıyken bu da görünmez",
        "También oculto mientras \"Copiar ruta del elemento\" esté desactivado",
    ),
    (
        "Geri Dönüşüm Kutusu ve hyperdownload listede",
        "La Papelera de reciclaje y hyperdownload en la lista",
    ),
    (
        "Yeni sürüm çıkınca kendiliğinden kurulur; hyperdownload bir şey indiriyorsa indirme bitene kadar bekler. Kapalıyken yeni sürüm durum çubuğunda haber verilir.",
        "Se instala sola cuando sale una versión nueva; si hyperdownload está descargando algo, espera a que termine la descarga. Desactivada, la barra de estado te avisa de que hay una versión nueva.",
    ),
    ("{t} içinde tamamlandı", "Completado en {t}"),
    (
        "hyperdownload şu an çalışmıyor: bir indirme başlayınca kendiliğinden açılır.",
        "hyperdownload no está en ejecución: se inicia solo cuando empieza una descarga.",
    ),
    ("Dosyayı sil", "Eliminar archivo"),
    (
        "sunucu bu addaki karakterleri desteklemiyor",
        "el servidor no admite los caracteres de este nombre",
    ),
    (
        "Kurulunca kenar çubuğuna hyperdownload satırı gelir; indirmeler orada görünür. Tarayıcıdan indirme alması için aşağıdaki tarayıcı uzantısını tarayıcınıza yükleyin. İndirme klasörünü ve sayfanın sekmede mi ayrı pencerede mi açılacağını aşağıdaki ayarlardan seçersiniz.",
        "Al instalarlo, aparece una fila de hyperdownload en la barra lateral; las descargas se ven ahí. Para que tome las descargas del navegador, carga en tu navegador la extensión de abajo. La carpeta de descargas y si la página se abre en una pestaña o en una ventana aparte se eligen en los ajustes de abajo.",
    ),
    (
        "Tarayıcının indirmelerini hyperdownload'a verir. Henüz mağazalarda değil, elle yüklenir: tarayıcınızın düğmesine basın (klasör hazırlanır, yolu panoya kopyalanır, tarayıcı açılır). Tarayıcıda adres çubuğuna chrome://extensions yazın (Edge: edge://extensions, Brave: brave://extensions), Geliştirici modunu açın, \"Paketlenmemiş öğe yükle\"ye basın ve klasör kutusuna yolu yapıştırın.",
        "Entrega las descargas del navegador a hyperdownload. Todavía no está en las tiendas y se carga a mano: pulsa el botón del navegador (la carpeta queda lista, su ruta se copia al portapapeles y el navegador se abre). En el navegador escribe chrome://extensions en la barra de direcciones (Edge: edge://extensions, Brave: brave://extensions), activa el Modo de desarrollador, pulsa \"Cargar descomprimida\" y pega la ruta en el cuadro de la carpeta.",
    ),
    ("hyperdownload ayarları", "Ajustes de hyperdownload"),
    (
        "Google Drive, OneDrive, Dropbox ve diğer bulut hesaplarınızdaki klasörlere göz atın ve dosya aktarın.",
        "Explora carpetas de la nube y transfiere archivos con Google Drive, OneDrive, Dropbox y otros proveedores.",
    ),
    (
        "hyperdrive, rclone kullanır. Bulut klasörlerini sekmelerde açabilir, aktarımları Durum Merkezi'nde izleyebilirsiniz. hyperdrive'ı kaldırsanız da hesaplarınız rclone yapılandırmasında kalır.",
        "hyperdrive usa rclone. Abre carpetas de la nube en pestañas y sigue las transferencias en el Centro de actividades. Si quitas hyperdrive, tus cuentas siguen en la configuración aparte de rclone.",
    ),
    (
        "Kurulumdan sonra aşağıdaki “hyperdrive hesaplarını göster” seçeneğini açın. Bir hesap ekleyip kenar çubuğundan seçin.",
        "Después de instalar, activa “Mostrar cuentas de hyperdrive” abajo. Agrega una cuenta y luego selecciónala en la barra lateral.",
    ),
    (
        "hyperdrive, rclone kullanır. Hesap bilgileri rclone yapılandırmasında saklanır.",
        "hyperdrive usa rclone. Los datos de la cuenta se guardan en la configuración de rclone.",
    ),
    ("hyperdrive hesabı ekle", "Agregar una cuenta de hyperdrive"),
    (
        "hyperdrive sağlayıcıları okunuyor…",
        "Leyendo proveedores de hyperdrive…",
    ),
    (
        "Bu hyperdrive sürümünde desteklenen sağlayıcı bulunamadı.",
        "Esta versión de hyperdrive no tiene proveedores compatibles.",
    ),
    (
        "hyperdrive sağlayıcıları okunamadı. Hesapları yenileyip tekrar deneyin.",
        "No se pudieron leer los proveedores de hyperdrive. Actualiza las cuentas e inténtalo de nuevo.",
    ),
    ("Hesap adı", "Nombre de la cuenta"),
    ("Sağlayıcı", "Proveedor"),
    (
        "hyperdrive adı için harf, rakam, boşluk veya _ - . + @ kullanın. Tek harf, başta tire ve başta veya sonda boşluk geçersizdir.",
        "Para el nombre de hyperdrive usa letras, números, espacios o _ - . + @. Evita una sola letra de unidad, un guion al inicio y espacios al principio o al final.",
    ),
    (
        "Bu adla bir hyperdrive hesabı zaten var.",
        "Ya existe una cuenta de hyperdrive con este nombre.",
    ),
    ("hyperdrive ile Google Drive", "Google Drive con hyperdrive"),
    ("İstemci kimliği", "ID de cliente"),
    ("İzin", "Permiso"),
    ("Tam erişim", "Acceso completo"),
    (
        "Aynı istemcinin gizli anahtarını girin. Google iznini tarayıcıda onaylayın.",
        "Escribe el secreto del mismo cliente. Aprueba el acceso en tu navegador.",
    ),
    ("İstemci gizli anahtarı", "Secreto de cliente"),
    (
        "hyperdrive hesabı ekleniyor. İşlem bitince yeniden deneyin.",
        "Se está agregando una cuenta de hyperdrive. Inténtalo de nuevo cuando termine.",
    ),
    (
        "hyperdrive hesapları değişti. Hesapları yenileyip tekrar deneyin.",
        "Las cuentas de hyperdrive cambiaron. Actualiza las cuentas e inténtalo de nuevo.",
    ),
    (
        "hyperdrive için tarayıcıda oturum açın.",
        "Inicia sesión en hyperdrive en tu navegador.",
    ),
    (
        "hyperdrive oturumu açılamadı. Yeniden denemeden önce hesapları kontrol edin.",
        "No se pudo iniciar sesión en hyperdrive. Revisa tus cuentas antes de intentarlo de nuevo.",
    ),
    (
        "hyperdrive hesabının eklenip eklenmediği doğrulanamadı. Tekrar denemeden önce hesapları kontrol edin.",
        "No se pudo confirmar si la cuenta de hyperdrive se agregó. Revisa tus cuentas antes de intentarlo de nuevo.",
    ),
    ("Siliniyor", "Eliminando"),
    (
        "hyperdrive hesabı ayarlanıyor…",
        "Configurando la cuenta de hyperdrive…",
    ),
    (
        "hyperdrive yanıtınızı bekliyor…",
        "hyperdrive espera tu respuesta…",
    ),
    (
        "hyperdrive ile kullanacağınız sağlayıcıyı seçin.",
        "Elige un proveedor para usar con hyperdrive.",
    ),
    (
        "Google Drive için erişim iznini seçin. Paylaşılan Drive seçimi oturum açtıktan sonra yapılır.",
        "Elige los permisos de acceso para Google Drive. Puedes seleccionar una unidad compartida después de iniciar sesión.",
    ),
    (
        "OneDrive oturumunu tarayıcıda açtıktan sonra sürücünüzü seçin.",
        "Inicia sesión en OneDrive en tu navegador y luego elige tu unidad.",
    ),
    (
        "Tarayıcıda Dropbox oturumunu açıp erişimi onaylayın.",
        "Inicia sesión en Dropbox en tu navegador y aprueba el acceso.",
    ),
    (
        "Yalnızca güvendiğiniz bir hesap ekleyin. Bazı sağlayıcılar yerel dosyalara erişebilir.",
        "Agrega solo una cuenta en la que confíes. Algunos proveedores pueden acceder a archivos locales.",
    ),
    (
        "1. Google Cloud'da Drive API'yi etkinleştirin.\n2. OAuth izin ekranını ayarlayıp masaüstü istemcisi oluşturun.\n3. Kimliği buraya, gizli anahtarı sonraki ekrana girin. Boş bırakırsanız rclone'un ortak kimliği denenir. Bu kimlik yakında çalışmayabilir.",
        "1. Activa la API de Drive en Google Cloud.\n2. Configura la pantalla de consentimiento de OAuth y crea un cliente de escritorio.\n3. Escribe aquí su ID y su secreto cuando se te pida. Déjalo en blanco para probar el ID compartido de rclone, que tal vez deje de funcionar pronto.",
    ),
    ("Bu alan zorunludur.", "Este campo es obligatorio."),
    (
        "Sağlayıcı yanıtı kabul etmedi. Tekrar deneyin.",
        "El proveedor no aceptó esta respuesta. Inténtalo de nuevo.",
    ),
    (
        "rclone'un Google Drive kılavuzunu aç",
        "Abrir la guía de Google Drive de rclone",
    ),
    ("Seçenekler", "Opciones"),
    ("Listeden bir değer seçin.", "Elige un valor de la lista."),
    (
        "Yeniden denemeden önce hyperdrive hesaplarını kontrol edin.",
        "Revisa tus cuentas de hyperdrive antes de intentarlo de nuevo.",
    ),
    (
        "hyperdrive hesaplarını göster",
        "Mostrar cuentas de hyperdrive",
    ),
    ("hyperdrive sürücüsü", "Unidad de hyperdrive"),
    ("Sürücü olarak bağla", "Montar como unidad"),
    ("Sürücüyü ayır", "Desmontar unidad"),
    ("Yine de ayır", "Desmontar de todos modos"),
    ("Bekle", "Esperar"),
    ("Okuma ve yazma", "Lectura y escritura"),
    ("Boş sürücü harfleri", "Letras de unidad disponibles"),
    ("Sürücü harfi", "Letra de unidad"),
    (
        "Boş sürücü harfi yok.",
        "No hay letras de unidad disponibles.",
    ),
    (
        "Listeden boş bir sürücü harfi girin.",
        "Escribe una letra de unidad disponible de la lista.",
    ),
    (
        "Önce hyperdrive sürücülerini ayırın.",
        "Primero desmonta las unidades de hyperdrive.",
    ),
    (
        "hyperdrive sürücüsü bağlanamadı. WinFsp kurulumunu ve sürücü harfini kontrol edin.",
        "No se pudo montar la cuenta de hyperdrive. Revisa la instalación de WinFsp y la letra de unidad.",
    ),
    (
        "Başka bir hyperdrive oturumu yazma önbelleğini kullanıyor.",
        "Otra sesión de hyperdrive está usando la caché de escritura.",
    ),
    (
        "hyperdrive sürücüsü ayrılamadı. Açık dosyaları kapatıp yeniden deneyin.",
        "No se pudo desmontar la cuenta de hyperdrive. Cierra los archivos abiertos e inténtalo de nuevo.",
    ),
    (
        "hyperdrive sürücüsünün durumu doğrulanamadı. Ayırmayı yeniden deneyin.",
        "No se pudo confirmar el montaje de hyperdrive. Intenta desmontar de nuevo.",
    ),
    (
        "Yüklenmeyi bekleyen hyperdrive dosyaları",
        "Archivos de hyperdrive pendientes de subir",
    ),
    (
        "{n} dosya henüz yüklenmedi. Şimdi ayırırsanız bu değişiklikler kaybolabilir.",
        "Si desmontas ahora, es posible que se pierdan los cambios de {n} archivo(s) que aún no terminan de subirse.",
    ),
    (
        "hyperdrive {n} dosya yüklüyor",
        "hyperdrive está subiendo {n} archivos",
    ),
    (
        "hyperdrive bekleyen yüklemeleri doğrulayamadı.",
        "hyperdrive no pudo revisar las subidas pendientes.",
    ),
    ("hyperdrive hesapları", "Cuentas de hyperdrive"),
    (
        "hyperdrive hesaplarını yenile",
        "Actualizar cuentas de hyperdrive",
    ),
    (
        "hyperdrive hesapları yükleniyor…",
        "Cargando cuentas de hyperdrive…",
    ),
    (
        "hyperdrive hesapları okunamadı",
        "No se pudieron leer las cuentas de hyperdrive",
    ),
    (
        "rclone tek harfli hesap adını sürücü harfi olarak okur. Bu hesabı hyperdrive ile kullanmak için rclone'da yeniden adlandırın.",
        "rclone lee un nombre de cuenta de una sola letra como letra de unidad. Renombra esta cuenta en rclone para usarla con hyperdrive.",
    ),
    (
        "hyperdrive hesapları kapalı",
        "Las cuentas de hyperdrive están desactivadas",
    ),
    (
        "hyperdrive dosya aktarımı",
        "Transferencia de archivos de hyperdrive",
    ),
    ("İndir ve önizle", "Descargar y previsualizar"),
    (
        "hyperdrive dosyayı indiremedi.",
        "hyperdrive no pudo descargar el archivo.",
    ),
    (
        "Dosya boyutu değişti veya okunamadı. Önizlemek için dosyayı indirin.",
        "El tamaño del archivo cambió o no está disponible. Descarga el archivo para previsualizarlo.",
    ),
    (
        "hyperdrive indirilen dosyayı doğrulayamadı.",
        "hyperdrive no pudo verificar el archivo descargado.",
    ),
    (
        "Windows İnternet bölgesi işareti iki geçici klasöre de yazılamadı. hyperdrive dosyayı paylaşmadı.",
        "Windows no pudo marcar el archivo como descargado de Internet en ninguna de las dos carpetas temporales. hyperdrive bloqueó el acceso a la copia.",
    ),
    (
        "Klasörleri aktarmak için Kopyala ve Yapıştır komutlarını kullanın.",
        "Usa Copiar y Pegar para transferir carpetas.",
    ),
    (
        "hyperdrive aktarımı sürüyor. Bittiğinde yeniden deneyin.",
        "Hay una transferencia de hyperdrive en curso. Inténtalo de nuevo cuando termine.",
    ),
    (
        "Bu ad veya konum hyperdrive aktarımı için kullanılamaz.",
        "Este nombre o esta ubicación no se pueden usar para una transferencia de hyperdrive.",
    ),
    (
        "hyperdrive işleminin sonucu doğrulanamadı. Yeniden denemeden önce ilgili klasörleri kontrol edin.",
        "No se pudo confirmar el resultado de la operación de hyperdrive. Revisa las carpetas afectadas antes de intentarlo de nuevo.",
    ),
    (
        "hyperdrive işlemi başarısız oldu. Bazı değişiklikler uygulanmış olabilir.",
        "La operación de hyperdrive falló. Es posible que algunos cambios se hayan aplicado.",
    ),
    (
        "Boş dosya oluşturulamadı.",
        "No se pudo crear el archivo vacío.",
    ),
    (
        "Yeniden adlandırma tamamlanamadı. Geçici adı kontrol edin.",
        "No se pudo terminar el cambio de nombre. Revisa el nombre temporal.",
    ),
    (
        "Klasörün adı tam olarak değiştirilemedi. Eski klasör hâlâ var.",
        "No se pudo cambiar el nombre de la carpeta por completo. La carpeta anterior todavía existe.",
    ),
    (
        "Öğe değişmiş veya adı birden fazla öğede kullanılıyor. Klasörü yenileyin.",
        "El elemento cambió o varios elementos comparten su nombre. Actualiza la carpeta.",
    ),
    ("Silinen öğe sayısı", "Elementos eliminados"),
    (
        "hyperdrive üzerinden silinsin mi?",
        "¿Eliminar de hyperdrive?",
    ),
    (
        "Silinen öğeler Windows Geri Dönüşüm Kutusu'na taşınmaz. Bu işlem rustyfiles içinde geri alınamaz.",
        "Los elementos eliminados no van a la Papelera de reciclaje de Windows. No puedes deshacer esta acción en rustyfiles.",
    ),
    (
        "Seçili klasörlerin tüm içeriği de silinecek.",
        "También se eliminará todo el contenido de las carpetas seleccionadas.",
    ),
    (
        "Bir klasörün üzerine yazılamaz. Atla veya İkisini de tut seçeneğini kullanın.",
        "No se puede sobrescribir una carpeta. Elige Omitir o Conservar ambos.",
    ),
    (
        "Klasör değiştirilirse içindeki dosyaların üzerine tek tek sorulmadan yazılır.",
        "Reemplazar una carpeta sobrescribiría los archivos que contiene sin preguntar por cada uno.",
    ),
    (
        "hyperdrive eklentisi kurulu değil",
        "El complemento de hyperdrive no está instalado",
    ),
    (
        "hyperdrive paketinde rclone.exe eksik veya boş.",
        "El paquete de hyperdrive no tiene rclone.exe o está vacío.",
    ),
    (
        "hyperdrive hesabı ayarını aç",
        "Abrir el ajuste de la cuenta de hyperdrive",
    ),
    ("Eklenti listesini aç", "Abrir la lista de complementos"),
    (
        "hyperdrive klasörü okunurken zaman aşımına uğrandı",
        "Se agotó el tiempo al leer la carpeta de hyperdrive",
    ),
    (
        "hyperdrive klasörüne erişim reddedildi",
        "Se denegó el acceso a la carpeta de hyperdrive",
    ),
    (
        "hyperdrive hesabı veya klasörü bulunamadı",
        "No se encontró la cuenta o la carpeta de hyperdrive",
    ),
    (
        "Diğer hyperdrive klasörleri yükleniyor",
        "Cargando otras carpetas de hyperdrive",
    ),
    ("hyperdrive yanıt vermedi", "hyperdrive no respondió"),
    (
        "hyperdrive klasörü okunamadı",
        "No se pudo leer la carpeta de hyperdrive",
    ),
    ("hyperdrive hesabı yok", "No hay cuentas de hyperdrive"),
    (
        "hyperdrive yanıt vermedi. Yeniden denemek için kapatıp açın.",
        "hyperdrive no respondió. Desactiva y activa esto para intentarlo de nuevo.",
    ),
    ("hyperdownload ile indir", "Descargar con hyperdownload"),
    (
        "hyperdownload kurulu değil: Ayarlar › Eklentiler'den kurabilirsiniz",
        "hyperdownload no está instalado: puedes instalarlo desde Ajustes › Complementos",
    ),
    (
        "Geri Dönüşüm Kutusu boşaltıldı mı doğrulanamadı",
        "No se pudo verificar si se vació la Papelera de reciclaje",
    ),
    (
        "Geri Dönüşüm Kutusu boşaltılamadı",
        "No se pudo vaciar la Papelera de reciclaje",
    ),
    (
        "Kopyalama ve taşıma işlerini sırayla çalıştır",
        "Poner en cola los trabajos de copiar y mover, uno a la vez",
    ),
    (
        "Yeni kopyalama ve taşıma işleri önceki bitene kadar sırada bekler.",
        "Los nuevos trabajos de copiar y mover esperan en fila hasta que termine el anterior.",
    ),
    ("Sırada bekliyor…", "En cola…"),
    (
        "İndirilenler rustyfiles sekmesinde açılsın",
        "Mostrar las descargas en una pestaña de rustyfiles",
    ),
    (
        "Kenar çubuğundaki hyperdownload satırı, hyperdownload'ın kendi penceresi yerine rustyfiles'ın sayfasını açar",
        "La fila de hyperdownload en la barra lateral abre la página de rustyfiles en lugar de la ventana propia de hyperdownload",
    ),
    (
        "Torrent başlayınca ve bitince bildir",
        "Avisar cuando empiece y termine un torrent",
    ),
    (
        "Windows bildirimi gösterir: videoysa İzle düğmesiyle, bitince Klasörde göster ile",
        "Muestra un aviso de Windows: con Ver en un video, y con Mostrar en la carpeta cuando termine",
    ),
    ("Torrent indiriliyor", "Descargando torrent"),
    ("Torrent indirildi", "Torrent descargado"),
    (
        "Kenar çubuğundaki hyperdownload satırı, sayfayı sekme yerine kendi penceresinde açar",
        "La fila de hyperdownload en la barra lateral abre la página en una ventana propia en lugar de una pestaña",
    ),
    ("Inal Sans (önerilen)", "Inal Sans (recomendada)"),
    (
        "En altta Ayarlar'ın üstünde, listede Etiketler'in altında (hyperdownload ile birlikte) ya da sabitlenmiş klasörlerin arasında",
        "En la parte de abajo, encima de Ajustes, en la lista debajo de Etiquetas (junto a hyperdownload) o entre las carpetas ancladas",
    ),
    (
        "Ctrl+çift tıklamayla klasörü yeni sekmede aç",
        "Ctrl+doble clic en una carpeta para abrirla en una pestaña nueva",
    ),
    (
        "Bir klasöre Ctrl ile çift tıklamak onu yeni sekmede açar; dosyalar normal şekilde açılır. Kapalıyken Ctrl+çift tıklama Explorer’daki gibi davranır.",
        "Hacer doble clic con Ctrl en una carpeta la abre en una pestaña nueva; los archivos se abren normalmente. Desactivado: Ctrl+doble clic se comporta como en el Explorador.",
    ),
    ("Emoji verileri", "Datos de emoji"),
    ("Çubuk görünümü", "Aspecto de la barra"),
    ("Çubuğun yeri", "Posición de la barra"),
    (
        "Çubuğu simgesinden sürükleyin; simgeye çift tıklamak onu kendi yerine döndürür",
        "Arrastra la barra por su icono; un doble clic en el icono la devuelve a su sitio",
    ),
    (
        "HyperSearch, ekranın üst kısmında açılan, yuvarlak köşeli dar bir çubuk olur",
        "HyperSearch se convierte en una barra estrecha de esquinas redondeadas que se abre en la parte superior de la pantalla",
    ),
    ("Parolayı göster", "Mostrar contraseña"),
    ("Parolayı gizle", "Ocultar contraseña"),
    (
        "Cam başlatılamadı: {reason}. Akrilik kullanılıyor.",
        "No se pudo iniciar el vidrio: {reason}. Se usa acrílico en su lugar.",
    ),
    ("yalnızca GPU", "solo GPU"),
    (
        "HyperGlass yalnızca ekran kartıyla çizilir. Arayüz işlemciyle çizilirken (Gelişmiş › Performans › Çizim yöntemi) yerine Akrilik kullanılır.",
        "HyperGlass solo se dibuja con la tarjeta gráfica. Mientras la interfaz se dibuja con el procesador (Avanzado › Rendimiento › Modo de dibujo), se usa acrílico en su lugar.",
    ),
    (
        "Bu bilgisayarın ekran kartı HyperGlass'ı çizemiyor (Direct3D 11 gerekir); yerine Akrilik kullanılıyor. HyperGlass'ı yeniden seçmek bir kez daha dener.",
        "La tarjeta gráfica de este PC no puede dibujar HyperGlass (necesita Direct3D 11), así que se usa acrílico en su lugar. Elegir HyperGlass otra vez lo intenta una vez más.",
    ),
    ("Kullanımdaki dosyalar", "Archivos en uso"),
    (
        "Kullanımdaki dosyalar ve programlar",
        "Archivos y programas en uso",
    ),
    (
        "Windows yalnızca klasörün kullanımda olduğunu bildiriyor; tam olarak hangi öğenin engellediği belirlenemedi.",
        "Windows solo informa de que la carpeta está en uso; no se pudo identificar el elemento exacto.",
    ),
    (
        "Windows bazı programlar için yalnızca klasörü bildiriyor; bu programların hangi dosyayı açtığı belirlenemedi.",
        "Windows solo informa de la carpeta de algunos programas; no se pudo identificar el archivo exacto que tienen abierto.",
    ),
    (
        "Klasör taraması sınırlıydı; sonuçlar eksik olabilir.",
        "El análisis de la carpeta fue limitado; los resultados pueden estar incompletos.",
    ),
    ("Çıkarılabilir", "Seguro para quitar"),
    ("Bu ayarı aç", "Abrir este ajuste"),
    (
        "FTP server is waiting for an answer",
        "El servidor FTP está esperando una respuesta",
    ),
    ("Sign in to {server}", "Iniciar sesión en {server}"),
    ("Kullanıcı adı", "Nombre de usuario"),
    ("Enter a user name.", "Escribe un nombre de usuario."),
    (
        "The server did not accept this sign-in. Try again.",
        "El servidor no aceptó este inicio de sesión. Inténtalo de nuevo.",
    ),
    (
        "The server asks for a sign-in. It is kept until rustyfiles closes and is not saved.",
        "El servidor pide iniciar sesión. Se guarda hasta que se cierre rustyfiles y no se almacena.",
    ),
];

/// Our texts for a locale by the id of their key: only the two Spanish ones have any.
pub(crate) fn texts(locale: &str) -> impl Iterator<Item = (u32, &'static str)> + use<> {
    let ours = if locale.starts_with("es") { ES } else { &[] };
    ours.iter().map(|&(key, es)| (crate::key_id(key), es))
}

#[cfg(test)]
mod tests {
    use super::ES;
    use crate::{EN, LOCALES, inflate, key_id, table};

    #[test]
    fn our_spanish_fills_only_what_upstream_lacks() {
        for (i, (code, packed)) in LOCALES
            .iter()
            .enumerate()
            .filter(|(_, l)| l.0.starts_with("es"))
        {
            let theirs: std::collections::HashMap<String, String> =
                serde_json::from_str(&inflate(packed)).unwrap();
            let shown = table(i as u16).unwrap();
            for (key, es) in ES {
                assert!(
                    EN.contains_key(key),
                    "no longer a text of the program: {key}"
                );
                assert!(
                    !theirs.contains_key(&format!("{:08x}", key_id(key))),
                    "{code} has its own now, ours can go: {key}"
                );
                assert_eq!(shown.get(&key_id(key)), Some(es), "{code}");
            }
            assert_eq!(
                shown.len(),
                theirs.len() + ES.len(),
                "{code}: every other text is upstream's"
            );
        }
        assert_eq!(super::texts("de").count(), 0);
    }
}
