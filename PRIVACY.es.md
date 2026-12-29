# Privacidad

[English](PRIVACY.md)

La aplicación no recoge nada sobre ti, no tiene cuentas propias y no envía nada a sus autores. Tu progreso, tus respuestas y tus ajustes solo están en tu equipo.

Solo se conecta con otros para lo que tú le pides y para saber si hay una versión nueva:

| Con | Cuándo | Qué recibe |
| --- | --- | --- |
| Los catálogos que vinculas, como los de GitHub | Al abrir la aplicación, al vincular uno o al buscar novedades | Tu dirección IP, como cualquier página |
| GitHub, para saber si hay una versión nueva de la aplicación | Al abrir la aplicación, salvo la de la Microsoft Store | Tu dirección IP |
| Quien ofrece el sistema de un laboratorio: su página de descargas o su registro de contenedores | La primera vez que haces un ejercicio con ese sistema | Tu dirección IP |
| GitHub, de donde se descarga el servidor SSH de Microsoft | La primera vez que haces un ejercicio con Windows | Tu dirección IP |
| Tu servidor Proxmox | Si lo conectas | Tu clave, y lo que necesitan los laboratorios |
| Tu Cisco Modeling Labs | Si lo conectas | Tu usuario y contraseña, y lo que necesitan los laboratorios |
| Cisco, desde el Cisco Modeling Labs instalado en este equipo | Si lo instalas, mientras está encendido | Las estadísticas de uso que envía ese programa. En la edición gratuita [no se pueden desactivar](https://developer.cisco.com/docs/modeling-labs/2-9/cml-free/) |
| Ubuntu y Docker, de donde se descarga lo que pide Cisco Modeling Labs | Si lo instalas en este equipo | Tu dirección IP |
| Tu cuenta en una nube | Si la conectas | Tus peticiones, firmadas con tu clave, y lo que necesitan los laboratorios |
| `checkip.amazonaws.com` | Si creas laboratorios en una nube | Tu dirección IP: solo desde ella se podrá entrar en tus máquinas |

- **Claves:** solo están en el almacén de credenciales de tu sistema. Ninguna certificación las recibe.
- **Programas que usas en un laboratorio:** si un ejercicio los comprueba, lo avisa antes. Solo se registran los que pide, aunque el sistema de la máquina puede apuntar otros en sus propios registros. Todo se queda en el laboratorio y se borra con él, menos lo que el resultado dice de ellos, que se guarda en tu equipo con tu progreso.
- **Certificaciones:** sus laboratorios ejecutan lo que han escrito sus autores, dentro de las máquinas del laboratorio. Si una certificación pide internet, esas máquinas pueden conectarse con otros.
- **Borrarlo:** en **Ajustes**, **Borrar todo**.

Si la instalas desde la Microsoft Store, Microsoft también puede recoger datos, como con cualquier aplicación de su tienda. Lo explica en su [declaración de privacidad](https://privacy.microsoft.com/privacystatement).
