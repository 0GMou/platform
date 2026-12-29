<p><picture>
  <source media="(max-width: 600px)" srcset="images/guide/cover-remote-small.es.svg">
  <img src="images/guide/cover-remote.es.svg" alt="Guía: Servidores y nube. Por si tu equipo no puede con un laboratorio, o prefieres no usarlo." width="100%">
</picture></p>

[English](remote.md) · [Guía](README.es.md)

<p align="center">
<a href="#proxmox-ve"><img src="images/guide/card-proxmox.es.svg" alt="Proxmox VE. Máquinas y simulacros, en tu servidor. No cuesta nada más." width="468"></a>
<a href="#cisco-modeling-labs"><img src="images/guide/card-cisco.es.svg" alt="Cisco Modeling Labs. Solo equipos de red. Basta la edición gratuita." width="468"></a>
<a href="#oracle-cloud"><img src="images/guide/card-oracle.es.svg" alt="Oracle Cloud. Máquinas Arm, sin simulacros. Solo usa lo que es gratis." width="468"></a>
<a href="#aws"><img src="images/guide/card-aws.es.svg" alt="AWS. Sin simulacros. Amazon te cobra lo que uses." width="468"></a>
</p>

Todo se hace en la página **Servidores y nube**, que explica cada paso y te da lo que hay que copiar.

**Qué se usa primero:** tu equipo, después tu servidor, y la nube solo si nada más sirve. En la misma página puedes elegir otro orden.

**Tus claves** solo están en el almacén de credenciales del sistema. No están en las copias de seguridad ni en los registros, y ninguna certificación las recibe. En Linux hace falta un almacén como GNOME Keyring o KWallet, y `secret-tool`.

## Proxmox VE

Necesitas la versión 9 o posterior.

1. En **Servidores y nube**, copia el script y pégalo en la consola del nodo, como root. Crea un usuario, un almacenamiento y dos redes solo para los laboratorios, `labs` y `labsout`. Si el servidor ya tiene otras con esos nombres, o cambios de su red sin aplicar, te lo dice y no hace nada.
2. Al terminar muestra la dirección, el token, el secreto y la huella. Escríbelos en la aplicación.
3. Compara la huella que te enseña la aplicación con la del script. Si no es la misma, no sigas.

Para usar el mismo servidor desde otro equipo, haz lo mismo en él. Cada uno tiene su propio token y su propia copia de los sistemas.

La clave solo gestiona lo que has preparado para los laboratorios, y no ve tus otras máquinas. Los ejercicios con solo una consola, o con Windows, necesitan Proxmox VE 9.1. El escritorio de Windows se abre en la web del servidor, en la que tienes que haber entrado antes.

## Cisco Modeling Labs

Los ejercicios con equipos de Cisco se hacen aquí porque su licencia solo permite usar en él sus imágenes. La aplicación no descarga ninguna ni se las da a nadie.

- **Instalarlo en este equipo.** Descarga de la página de Cisco los dos archivos de CML-Free, sin descomprimirlos, y elige su carpeta. La aplicación crea una máquina virtual en Hyper-V o KVM, la enciende cuando un laboratorio la necesita y la apaga después. Necesita 8 GB de memoria libres y hasta 40 GB de disco.
- **Usar el que ya tienes.** Desde la versión 2.11, con su dirección y su usuario.

Al usarlo:

- **Entrar:** por la consola de cada equipo, con una orden para tu terminal. Mientras se corrige, la aplicación usa esa consola, y después te la devuelve.
- **Lo que dejes abierto se cierra.** Antes de corregir o guardar, la aplicación sale con `exit` de las sesiones que tengas abiertas en la consola, también con otros equipos por `telnet` o `ssh`, y entra de nuevo con las contraseñas del ejercicio. Si no, podría tomar el otro equipo por este. Si has puesto una contraseña que no es la del ejercicio, no puede entrar, y te lo dice.
- **Solo su propia consola.** Desde un equipo solo se llega a la consola de otro por un servidor de consolas, y ahí `exit` te deja en el mismo sitio. Si usas uno, cierra tú esa conexión antes de corregir o guardar.
- **Guardar o volver a un punto:** cada equipo arranca con la configuración que tenía, porque el simulador no guarda su memoria. Un equipo sin orden para guardar, como los ordenadores con Alpine, solo conserva eso: los archivos que dejes en él se pierden. Si cierras la aplicación y no puede entrar en un equipo, ese sigue desde lo último que se guardó en él. Los demás conservan lo que tenían, y la aplicación te lo dice cuando la abres de nuevo.
- **En un simulacro que reinicia las máquinas:** solo cuenta lo que hayas guardado en cada equipo. Si dejas una tarea y vuelves a ella, lo que habías hecho ya está guardado.
- **Límite de la edición gratuita:** 5 equipos encendidos a la vez, contando los tuyos.

## Oracle Cloud

Solo usa lo que tu cuenta tiene gratis: 2 procesadores, 12 GB de memoria, 200 GB de disco y 5 copias de disco, **entre todos los laboratorios y todo lo demás que haya en la cuenta**. Antes de crear o encender algo pregunta cuánto está ocupado, y lo que no cabe no se crea.

- Un laboratorio apagado sigue contando hasta que lo borras.
- Las horas gratuitas son para 2 procesadores encendidos todo el tiempo. La aplicación no sabe lo que la cuenta gastó antes en el mes.
- Los laboratorios que necesitan más, una máquina en dos redes, máquinas dentro de otras o IPv6 no se pueden hacer aquí, y la aplicación dice por qué.

## AWS

> **Cuidado. Amazon te cobra lo que uses.** Usa una cuenta solo para esto: con la clave se puede cambiar todo lo que tenga la cuenta en los servicios que usen tus certificaciones. Borra los laboratorios al terminar.

- **Antes de crear nada** ves lo que cuesta en tu región, encendido y apagado, y tienes que aceptarlo. Si después cambia algo o sube el precio, se vuelve a preguntar.
- **Lo que no se puede saber:** si la certificación crea algo más en tu cuenta, lo ves entero antes, pero su precio tienes que mirarlo en la página de Amazon.
- **Mientras exista,** lo que sigue costando está siempre a la vista en la barra de arriba.
- **Tope al mes:** al principio son 5 dólares, y lo cambias en **Servidores y nube**. La aplicación cuenta lo que cuestan las máquinas encendidas y los discos, avisa al 80 % y, al llegar, apaga las máquinas y no enciende ni crea más. Los discos siguen costando hasta que borras el laboratorio.
- **Lo que el tope no cuenta:** los puntos de recuperación, el tráfico, lo que creas tú en la cuenta y las máquinas cuyo precio no se supo. Para eso, crea además en la consola de Amazon un presupuesto con aviso por correo, que es gratis.
- **Una sola región:** los permisos que copias solo dejan cambiar cosas en la región que eliges al conectar.
- **Lo que no se puede hacer aquí:** laboratorios con máquinas dentro de otras, con IPv6 o con direcciones que Amazon no deja juntar. La aplicación dice por qué antes de empezar.

### Ejercicios en tu propia cuenta

En algunos ejercicios creas tú los recursos en tu cuenta:

1. La aplicación te da una clave que dura una hora y solo puede gestionar los tipos de recursos del ejercicio.
2. Mientras el laboratorio está abierto, apunta lo que aparece. Eso es lo que borra al final.
3. Si algo apareció mientras no miraba, o no es tuyo, lo dices antes de que se borre nada.

Si abres otro laboratorio que puede crear los mismos tipos de recursos en la cuenta, la clave del primero se cierra: con los dos abiertos, nadie sabría de cuál es cada cosa. Lo que habías creado en él se queda. Al entrar de nuevo en él, o al empezar uno de sus ejercicios, se abre y se cierra el otro. Si has usado la clave hace poco, cambiar de laboratorio o borrar uno puede tardar un minuto más, que es lo que Amazon puede tardar en mostrar algo nuevo.

Si en la región ya hay algo que funciona, o puede funcionar, con un rol, y es de un tipo que la clave puede cambiar, el laboratorio no se abre: con ella se podrían usar los permisos de ese rol. Por lo mismo, no crees algo así por tu cuenta mientras está abierto.

## Qué pasa al cerrar, y si algo falla

| | Al cerrar la aplicación | Si tu equipo deja de responder | Qué sigue contando o costando |
| --- | --- | --- | --- |
| **Proxmox** | Se guardan, salvo que elijas dejarlas encendidas | Se apagan solas a las 4 horas | Nada |
| **Oracle Cloud** | Se apagan siempre | Se apagan solas a la media hora | Oracle las cuenta como encendidas hasta que vuelves a abrir la aplicación |
| **AWS** | Se apagan siempre | Se apagan solas a la media hora | Los discos, hasta que borras el laboratorio. Si se apagó sola, también su dirección IP, hasta que vuelves a abrir la aplicación |

> **Cuidado.** Una máquina que se ha quedado colgada no puede apagarse sola. Si tu equipo se estropea con un laboratorio de AWS encendido, mira la consola de Amazon.

**Al borrar,** solo se borra lo que lleva la marca del laboratorio. Si no hay conexión, se intenta de nuevo hasta conseguirlo, también después de cerrar la aplicación a la fuerza. Lo que lleva la marca pero no es de ningún laboratorio de este equipo se muestra para que puedas borrarlo.

En la nube, una máquina guardada conserva sus archivos, pero no lo que estaba en marcha.

## Qué se ha probado

| Entorno | Probado de verdad | Solo con algo que se comporta igual |
| --- | --- | --- |
| **Proxmox VE** | En un servidor creado para las pruebas, dentro de un contenedor | Un servidor físico está sin probar. Si algo no funciona en el tuyo, abre una incidencia |
| **Cisco Modeling Labs** | CML-Free 2.11 instalado por la aplicación en Hyper-V, con `iol-xe`, `ioll2-xe` y `alpine` | En KVM, en un servidor tuyo o con otros equipos |
| **Oracle Cloud** | Una cuenta de Madrid, desde Windows | Varias máquinas a la vez, otras regiones y desde Linux |
| **AWS** | Una cuenta de Irlanda, desde Windows | Otras regiones, desde Linux, y máquinas y recursos de la cuenta a la vez |

En las dos nubes se ha probado crear, entrar, corregir, volver a un punto, apagar, encender y borrar, también cerrando la aplicación a la fuerza a mitad, sin dejar nada en la cuenta. En AWS, también crear recursos de la cuenta, el tope al mes y lo que su clave no puede hacer.
