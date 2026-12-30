# Cambios

[English](CHANGELOG.md)

## 1.0.0

Primera versión con descarga.

- **Tus datos:** la copia de seguridad se hace también mientras usas la aplicación, y si algo se estropea lo dice arriba de todo hasta que se resuelve. También se hace otra antes de que una versión nueva cambie los datos. Solo usa carpetas suyas, y no borra lo que no ha creado.
- **Lo que cuesta dinero:** ves todo lo que una certificación va a crear en tu cuenta, y se vuelve a preguntar si cambia. En AWS hay un tope de gasto al mes, que al principio es de 5 dólares: al llegar, se apagan las máquinas. Su clave necesita permisos nuevos: cópialos otra vez en «Servidores y nube».
- **Simulacros que no se pueden corregir:** se pueden terminar sin perder lo que ya está corregido.
- **Hyper-V:** se explica qué permiso da a tu usuario, y se quita al borrar todo o al desinstalar.
- **Laboratorios de otra versión:** se ven y se pueden borrar.
- **Avisos:** los de algo que ha fallado se quedan hasta que los cierras.
- **Versiones nuevas:** la aplicación avisa en Inicio cuando hay una, y tú decides si la instalas.
- **Uso sin ratón y ventanas bajas:** se puede saltar el menú, los bordes de lo que se pulsa se distinguen mejor, y «Ajustes» está siempre a la vista.
- **Equipos de red:** laboratorios con routers y conmutadores de Cisco, en tu Cisco Modeling Labs, que la aplicación puede instalar en este equipo a partir de lo que descargas de Cisco. Se entra por su consola, y por ella los configura y corrige la aplicación. El formato sirve también para los de otras marcas.
- **Tus propias imágenes:** en «Imágenes» puedes usar un disco tuyo, con el Linux que tengas, en lugar del que descarga la certificación. Se comprueba antes de usarlo, y una certificación puede decir qué archivos admite, por su SHA-256. Funcionan en Hyper-V, KVM y Proxmox, y no en contenedores ni en una nube.
- **Sistemas desde su ISO:** si la certificación dice cómo, basta con la ISO de instalación de un sistema de la familia de Red Hat. La aplicación lo instala sola una vez, sin red, y usa ese disco en todos los laboratorios. Si el instalador falla o se para por su cuenta, como puede pasar con el equipo muy cargado, lo intenta otra vez. En Hyper-V y KVM.
- **Máquinas con Windows:** ejercicios con Windows Server y Windows 11, solos o en un dominio, en Hyper-V, KVM y Proxmox VE. Tú pones la ISO y la aplicación la instala sola, sin pedir ninguna clave. Se entra por el escritorio o por un terminal, y el laboratorio dice cuándo deja de funcionar una evaluación.
- **Laboratorios que tardan en prepararse:** si la certificación lo pide, se preparan una vez y los siguientes empiezan desde ahí, como un clúster ya montado. Lo guardado se ve y se borra en «Imágenes». En Hyper-V y KVM.
- **Datos que solo tienes tú:** una certificación puede pedirte, por ejemplo, la clave de una suscripción. Se guarda en el almacén de claves del sistema, solo la reciben sus laboratorios y no aparece en los registros. Al borrar un laboratorio se devuelve lo que ocupaba en tu cuenta.
- **Máquinas y nube en el mismo laboratorio:** un ejercicio puede tener máquinas y recursos en tu cuenta de AWS, y corregir los dos lados. Todavía no en los simulacros.
- **Máquinas que no arrancan:** ejercicios de recuperar una contraseña perdida o reparar un arranque, en los que solo tienes la consola de la máquina, en tu propio terminal. En práctica y en simulacros, con Hyper-V, KVM y Proxmox. Si ya tenías conectado un servidor Proxmox, vuelve a ejecutar su script.
- **Máquinas que se instalan por la red:** un ejercicio puede tener una máquina vacía que arranca por la red, para que prepares el servidor que la instala. Con Hyper-V, KVM y Proxmox.
- **Formato 1.0:** es el primero estable. Las certificaciones escritas para uno anterior hay que adaptarlas.
- **Prácticas que no se memorizan:** una certificación puede tener una batería de ejercicios de cada tema, y cada práctica encadena algunos al azar, con otros datos. Primero salen los que has hecho menos veces, lo que te saltas queda resuelto para el siguiente, y puedes repetir una práctica tal como fue. Los simulacros también sortean tantas tareas de cada tema como tenga el real, siempre con una duración y una dificultad parecidas. Los tests sacan algunas preguntas cada vez.
- **Ejercicios con respuesta:** pueden pedirte que escribas lo que averiguas dentro de las máquinas. En práctica se te dice si es correcta, y en un simulacro no hasta el final.
- **Penalización de un simulacro:** cada uno puede decir cuánto resta un fallo, como una parte de sus puntos. Una pregunta en blanco nunca resta.
- **Sistemas con BIOS:** una máquina puede usar uno que no arranca con UEFI. En Hyper-V, KVM y Proxmox.
- **Enlaces sin direcciones:** algunos ejercicios pueden dejar en tus manos las direcciones de una red. No en contenedores ni en una nube.
- **Ejercicios en tu cuenta:** pueden partir de algo ya creado y continuar desde otro ejercicio.
- **Simulacros en las mismas máquinas:** los ejercicios de un escenario pueden ocurrir en las mismas, como en los exámenes con un solo entorno.
- **Simulacros por partes:** cada una puede tener su tiempo, un descanso después, una nota mínima y sus propias preguntas de cada tema.
- **Preguntas:** respuestas con un número y su margen, huecos para completar, zonas de una imagen, opciones que valen una parte y casos con varias preguntas juntas.
- **Lecciones:** vídeos y sonidos con subtítulos, avisos, archivos para descargar y enlaces a cualquier otra parte.
- **Temario oficial:** cómo llevas cada punto, y cómo te ha ido en él en un simulacro. Al fallar un objetivo, qué repasar.
- **Reloj de los simulacros en Linux:** también va en una ventana por encima de las demás, que puedes mover. Hace falta un escritorio con X11 o con XWayland, como GNOME.
- **Automatización:** un ejercicio puede comprobarse en máquinas recién preparadas, para saber que lo hace lo que has escrito. Después lo recuperas todo como lo dejaste. En un contenedor o en una nube, las demás máquinas no se tocan, para que siga lo que tengas en marcha en ellas.
- **Páginas de las máquinas:** un botón abre en tu navegador las que ofrece un laboratorio, aunque no tenga internet.
- **Autores:** lo que guardas en la carpeta de tu catálogo se ve al momento, con sus errores. Cada ejercicio puede probarse con su solución, desde su página o todos con `--test`, que además lo hace detrás de cada uno que puede ir antes.
- **Instalador de Windows:** ahora es un MSI, hecho con lo que ya trae Windows. Hyper-V lo prepara la aplicación, con un botón, cuando un laboratorio lo necesita.
- **Programa de las máquinas:** el que responde a la aplicación desde dentro es ahora un solo programa pequeño para Linux y Windows. Ya no necesita Python, ni que Windows lo compile en su primer arranque.
- **Menos código de otros:** desaparece una de cada cuatro librerías que llevaba el programa, y se construye con versiones fijas de fuentes oficiales.

Corregido al probar la aplicación con certificaciones hechas para romperla:

- **Bloqueos:** una certificación podía dejar la aplicación sin responder o sin memoria. El formato tiene ahora límites, muy por encima de lo que necesita una real.
- **Notas:** se rechazan los exámenes que se aprueban en blanco o que no se pueden aprobar, y las respuestas correctas que no se pueden escribir.
- **Catálogos:** una entrada mal hecha ya no oculta las demás, y la aplicación dice cuáles no puede leer.
- **Lo que pide una certificación:** si al descargarla no coinciden su licencia, sus laboratorios o sus imágenes con lo que decía el catálogo, no se instala.
- **Redes:** un laboratorio no puede usar direcciones reservadas, como las del propio equipo.

Corregido tras probar los laboratorios en cuentas reales de AWS y Oracle Cloud:

- **AWS, encender:** una máquina podía encenderse sin dirección, o no encontrarse recién creada.
- **AWS, puntos:** guardar dos puntos seguidos fallaba, y un disco borrado mientras se copiaba seguía horas en la cuenta.
- **Oracle Cloud, puntos:** un laboratorio con un segundo disco no podía volver a un punto, ni volver a empezar un ejercicio si habías guardado uno propio.
- **Oracle Cloud, apagar:** una máquina que se apaga sola se recupera cuando hace falta. Las cuotas de la cuenta también limitan toda la región, así que cópialas otra vez si ya la habías conectado.
- **Conectar Oracle Cloud:** se copia y se pega en su web, como en AWS, sin ejecutar ningún script. Los pasos están en «Servidores y nube» y, si falta algo, la aplicación dice cuál revisar.

Una certificación ya instalada que no cumpla los límites nuevos aparece con sus errores.

Corregido al cerrarla, desenchufarla y llenarle el disco en los peores momentos:

- **Volver a abrirla:** cerrarla a la fuerza mientras se corregía un simulacro, o restaurar una copia dañada, podía dejarla sin poder abrirse.
- **Apagones:** una certificación recién instalada podía quedar vacía, y las máquinas de un laboratorio sin nadie que las borrara.
- **Archivos dañados:** las máquinas de un laboratorio cuyo registro no se puede leer se encuentran y se borran. Una copia dañada se rechaza antes de cambiar nada.
- **Proxmox:** crear un laboratorio fallaba, como si la clave no tuviera permiso, si en ese momento se estaba borrando otro en el mismo servidor.
- **Entrar tras un cierre forzado:** si la aplicación moría mientras un simulacro cambiaba de tarea, sus máquinas no te dejaban entrar durante un minuto como mucho, o hasta reiniciarlas en el caso de los equipos de red. Ahora se abren al volver a iniciarla.
- **Reloj del equipo:** cambiarlo durante un simulacro no da ni quita tiempo.
- **Disco lleno:** un simulacro cuyo tiempo acaba sin sitio en el disco se entrega cuando vuelve a haberlo. Si se llena mientras se preparan sus máquinas, esa espera no gasta tiempo. En Hyper-V, un laboratorio que se queda sin sitio lo dice y sigue donde estaba cuando vuelve a haberlo, y volver a un punto sin sitio ya no lo estropea.
- **Discos en uso:** si otro programa tiene abierto un disco de un laboratorio de Hyper-V, encenderlo, apagarlo o volver a un punto lo dice y no cambia nada.
- **Arranques que no terminan:** de vez en cuando Hyper-V no llega a encender una máquina. En los ejercicios con solo una consola contaba como un arranque que no habías reparado. Ahora se apaga y se enciende otra vez antes de darlo por fallado.
- **Simulacros:** mientras hay uno abierto no se pueden consultar las respuestas de lo que practicaste de su certificación. Empezarlo dos veces a la vez ya no devuelve internet.
- **Copias de seguridad:** con el reloj mal durante un tiempo, dejaban de hacerse las diarias.
- **Otros programas:** un servidor web tuyo en este mismo equipo podía cerrar la sesión de la aplicación en el navegador.

Corregido tras revisar los fallos conocidos de las librerías:

- **Subir a Proxmox:** si el archivo se acortaba mientras se enviaba, la subida no terminaba nunca.
- **Conexiones lentas:** con IPv6 mal configurado, o si Windows no podía consultar si un certificado está revocado, un catálogo o una imagen podían parecer fuera de línea.
- **Terminal de una máquina en la nube:** en Windows podía quedarse abierto al terminar.
- **Copias de seguridad:** algunas notas con decimales volvían con una diferencia mínima.
- **Imágenes:** un TAR que acaba antes que su disco se rechaza, en vez de dar un disco incompleto.

## 0.9.0

Revisión de seguridad, instaladores y kit de autor completo.

- **Oracle Cloud:** los ejercicios con máquinas, en tu cuenta, en procesadores Arm y solo con lo que tiene gratis. Lo que no cabe no se crea. Todavía no se ha probado en una cuenta real, solo con algo que se comporta como ella.
- **Instalador de Windows:** cierra la versión anterior guardando sus laboratorios, prepara Hyper-V si quieres y avisa antes de desinstalar si quedan laboratorios.
- **Instalador de Linux:** para tu usuario, sin ser administrador.
- **Microsoft Store:** el mismo programa en su paquete. Ninguno de los tres se ha publicado todavía.
- **Borrar todo:** en Ajustes, antes de desinstalar. Borra los laboratorios estén donde estén, también los de un simulacro a medias, las imágenes, las claves y tu progreso.
- **Kit de autor:** un ejemplo completo, toda la guía en un solo texto para una IA, y cómo probar una certificación antes de publicarla. Está en [standard](https://github.com/0GMou/standard/blob/main/author-kit/guide.es.md).

Corregido en la revisión de seguridad:

- **Órdenes en tu equipo:** con Podman en Linux, una certificación maliciosa podía ejecutar órdenes fuera de su contenedor mediante la dirección de una máquina.
- **Copias de seguridad:** una copia manipulada podía hacer que la aplicación escribiera o borrara en otras carpetas al recuperarla.
- **Otros usuarios del equipo:** en Linux podían entrar en la aplicación mientras estaba abierta. Las carpetas de los datos ahora solo son tuyas.
- **Imágenes:** se rechaza un disco que dependa de otro archivo del equipo, y no se termina de descomprimir uno que llenaría el disco.
- **Límites:** para lo que envía una página sin permiso, para lo que responde una máquina y para los programas de un contenedor.

Los laboratorios de la 0.8 siguen funcionando.

## 0.8.0

Laboratorios en otros equipos: un servidor Proxmox VE, o una cuenta de AWS.

- **Proxmox:** los mismos ejercicios y simulacros, en tu servidor. Un script lo prepara una sola vez, y la clave de la aplicación no puede ver nada más allí.
- **AWS:** los ejercicios con máquinas, en redes propias. El precio se consulta a Amazon y no se crea nada hasta que lo aceptas. Todavía no se ha probado en una cuenta real, solo con algo que se comporta como ella.
- **Tu cuenta:** algunos ejercicios se hacen en la propia cuenta, con una clave que dura una hora. La aplicación corrige lo que creas y lo borra al final, y nada más.
- **Claves:** en el almacén de credenciales del sistema, y en ningún otro sitio.
- **Nada encendido:** lo que se borra se intenta de nuevo hasta conseguirlo, también tras un cierre a la fuerza o sin conexión. Las máquinas se apagan solas si este equipo deja de responder, y los restos de otros laboratorios se muestran para que puedas borrarlos.
- **Servidores y nube:** una página nueva para conectarlos y elegir dónde se hacen los laboratorios.

Los laboratorios de la 0.7 siguen funcionando.

## 0.7.0

Laboratorios en Linux, y contenedores.

- **KVM:** los mismos ejercicios y simulacros que en Hyper-V, con el mismo resultado. Usa QEMU directamente, sin ser administrador y sin instalar ningún servicio.
- **Contenedores:** con Podman o Docker, en Windows y en Linux, para los ejercicios que no necesitan una máquina completa. Los que sí la necesitan lo dicen antes de empezar.
- **Varios entornos a la vez:** cada ejercicio va al primero que puede hacerlo y su laboratorio se queda ahí. Si uno deja de responder, los laboratorios de los demás siguen funcionando.
- **Simulacros en Linux:** también se puede cortar internet en todo el equipo. El reloj sigue estando solo en la página.
- **Reloj de los simulacros:** se detiene mientras la aplicación prepara las máquinas al cambiar de tarea o al volver a su inicio.
- **Arranques que no terminan:** muy de vez en cuando, el sistema de una máquina no llega a responder al encenderla. En vez de fallar a los cinco minutos, se apaga y se enciende otra vez, sin perder nada de su disco; si es nueva, se vuelve a crear el laboratorio. Lo que dijo la máquina queda en la actividad.

Correcciones en Hyper-V:

- **Red:** al encender un laboratorio o volver a un punto, las máquinas se quedaban sin red durante unos segundos cuando ya se podía usar. Ahora no está listo, ni empieza el reloj de un simulacro, hasta que la red funciona. Tarda unos segundos más.
- **Reinicios:** a veces Hyper-V tarda minutos en devolver una máquina que se reinicia, o no la devuelve nunca. Ahora la aplicación la apaga y la enciende.
- **Laboratorios de la 0.5:** un ejercicio que ya estaba empezado perdía los puntos de los programas usados, que entonces no se registraban. Ahora no cuentan en la nota.

Los laboratorios de la 0.6 siguen funcionando.

## 0.6.0

Simulacros de examen completos, de principio a fin.

- **Preparación:** se eligen las preguntas y las tareas, y se crean todas las máquinas antes de que empiece el reloj.
- **Reloj:** siempre a la vista en la página y, en Windows, en una ventana por encima de las demás. Al acabar el tiempo se entrega solo. Se puede pausar si el examen lo permite.
- **Ejercicios independientes:** cada uno parte de su propio punto y se conserva como lo dejas al pasar a otro.
- **Internet:** cortado en las máquinas o, si lo activas y lo confirmas, en todo el equipo. Vuelve al entregar y también si la aplicación se cierra a la fuerza.
- **Entrega:** congela las máquinas, cierra tu acceso y corrige, reiniciando antes si la certificación lo exige. Una máquina que ya no arranca cuenta como tarea sin conseguir.
- **Resultado:** la nota, los bloques o todo corregido, según lo que muestre el examen real. Los trabajos escritos se revisan con una lista.
- **Procedimiento:** los ejercicios pueden comprobar qué programas has usado, y limitar algunos. Se avisa antes, y el registro se borra con el laboratorio.
- **Repetir:** otro simulacro, o el mismo con las mismas preguntas y datos.

La interfaz está más ordenada:

- **Menú:** siempre a la vista, sin plegarse. Desde él se cambia de una certificación a otra.
- **Pantallas:** el título está en la barra de arriba, y todas siguen la misma regla: cada caja mide lo que contiene y se apilan en tres columnas, con el mismo espacio entre ellas y repartidas para que acaben lo más parejas posible. Ninguna cambia de sitio mientras se trabaja con un laboratorio: lo que se está haciendo ocupa el lugar de los botones. El orden es siempre el mismo: lo que toca hacer, el contenido y los datos de consulta. El inicio y el resumen de cada certificación muestran lo siguiente que hacer, con su botón.
- **Laboratorios:** cada uno enseña el esquema de sus redes, con las máquinas que une cada una, y se ve cuánta memoria y disco usan entre todos.
- **Aspecto:** esquinas más redondeadas, interruptores de encendido y apagado, y ninguna barra de desplazamiento a la vista. Lo que continúa se difumina en el borde.

Corregido:

- **Cierre a la fuerza:** los laboratorios se guardan también cuando Windows tarda en soltar los archivos de la aplicación, y volver a abrirla en ese momento ya no lleva a una página que no responde.
- **Encender un laboratorio:** ya no falla si a la vez se borra otra máquina de Hyper-V.

## 0.5.0

Laboratorios completos: varias máquinas y redes, y varios laboratorios a la vez.

- **Varias máquinas:** se crean, se congelan, se guardan y vuelven atrás juntas, así que siguen conectadas entre sí.
- **Ejercicios encadenados:** al superar uno, pasas al siguiente en el mismo laboratorio.
- **Memoria compartida:** los laboratorios encendidos ceden la memoria que no usan, y ninguno baja del mínimo de su certificación. Si no cabe otro, la aplicación dice cuánta falta y puedes elegir cuál guardar. Si la que se acaba es la de Docker o Podman, solo ofrece los de contenedores.
- **Internet:** solo en los laboratorios que lo piden, sin acceso a los demás, a tu equipo ni a tu red. Convive con las redes NAT que ya tengas.
- **Entrar:** la orden que da la aplicación funciona también en el terminal de Git para Windows.
- **Corrección:** se puede comprobar si una máquina llega a otra. El salto de línea final de un archivo ya no hace fallar una expresión regular.

También tiene una interfaz nueva, en negro, gris y blanco, con el rojo para la acción principal, para saber dónde estás y para lo que va mal.

- **Menú lateral:** siempre a la vista y por grupos, con las secciones de la certificación que estás usando. Se puede plegar, y en una ventana estrecha se abre encima.
- **Barra superior:** cambia de certificación y muestra las operaciones en curso y los laboratorios encendidos desde cualquier pantalla.
- **Inicio:** con qué puedes continuar, tus laboratorios, tus certificaciones y lo último que ha ocurrido.
- **Ejercicios:** el enunciado y los objetivos a un lado; la nota, «Corregir» y las máquinas, siempre a la vista al otro. Los tests siguen la misma disposición.
- **Laboratorios:** cada uno tiene su pantalla, con sus máquinas, sus redes y sus puntos de recuperación.
- **Tema:** oscuro o claro, a elegir.

Los laboratorios de la 0.4 siguen funcionando.

## 0.4.0

Primeros laboratorios: una máquina Linux en Hyper-V, en Windows.

- **Ejercicios:** la aplicación crea la máquina, deja resuelto lo que el ejercicio necesita antes y la prepara. Entras desde tu propio terminal.
- **Corrección:** por cómo queda la máquina, también después de reiniciarla, y dice qué falta en cada objetivo. Funciona aunque la red del laboratorio esté rota.
- **Volver atrás:** puntos de recuperación, empezar de nuevo un ejercicio y repetir un intento antiguo con los mismos datos.
- **Sin restos:** un laboratorio se borra con todo lo que creó, también si la aplicación se cierra a la fuerza a medias. Al cerrar, las máquinas se guardan, o siguen encendidas si lo prefieres.
- **Límites claros:** lo que esta versión aún no puede hacer, o lo que tu equipo no alcanza, se dice antes de crear nada.

Los datos de la 0.3 se conservan. Cuando la 0.4 los abre, la 0.3 ya no puede usarlos.

## 0.3.0

Primera versión de la aplicación. Aún no tiene laboratorios (0.4) ni simulacros de examen (0.6): solo los enumera.

- **Catálogo:** enlaza repositorios de GitHub o carpetas de tu equipo, instala certificaciones, actualízalas (a mano o automáticamente) y vuelve a la versión anterior.
- **Interfaz adaptable:** cada certificación muestra solo los apartados que tiene.
- **Aprendizaje:** teoría con ejercicios, tests, y progreso por bloque y por intento. Una pregunta que cambia con una actualización conserva su resultado, con una etiqueta.
- **Sin conexión:** todo lo instalado funciona sin internet.
- **Copias de seguridad:** automáticas, y en un archivo para exportar o importar.
- **Idiomas:** español e inglés.

El programa no está firmado, así que Windows puede mostrar un aviso la primera vez que se abre.
