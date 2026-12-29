<p><picture>
  <source media="(max-width: 600px)" srcset="images/guide/cover-labs-small.es.svg">
  <img src="images/guide/cover-labs.es.svg" alt="Guía: Usar los laboratorios. Entra, prueba, vuelve atrás y sigue otro día." width="100%">
</picture></p>

[English](labs.md) · [Guía](README.es.md)

## Qué pasa cuando empiezas un ejercicio

<p><picture>
  <source media="(max-width: 600px)" srcset="images/guide/how-labs-work-small.es.svg">
  <img src="images/guide/how-labs-work.es.svg" alt="Una pantalla, con un 1, unida por un cable a un grupo de tres máquinas con su propia red, con un 2. La aplicación, con un 3, llega a las máquinas por otro camino" width="100%">
</picture></p>

1. **Tú entras desde tu terminal**, con la orden que te da la aplicación.
2. **Las máquinas están en su propia red.** Se crean para el ejercicio y se borran con el laboratorio.
3. **La aplicación las mira por otro camino**, sin usar esa red. Por eso puede corregir aunque la hayas dejado rota.

## La página del laboratorio

Se abre con el enlace **Laboratorio** del ejercicio, o desde **Laboratorios**. Además de las máquinas, tiene:

<p><picture>
  <source media="(max-width: 600px)" srcset="images/guide/lab-small.es.webp">
  <img src="images/guide/lab.es.webp" alt="Tres partes de la página de un laboratorio, numeradas: los puntos de recuperación, las redes y el botón Borrar el laboratorio" width="100%">
</picture></p>

1. **Puntos de recuperación.** Elige **Crear un punto** antes de probar algo delicado, y **Volver a este punto** si sale mal. Lo que hayas hecho después se pierde.
2. **Redes.** Qué máquina está en cada una y con qué dirección.
3. **Borrar el laboratorio.** Libera el disco: se borran sus máquinas, sus puntos y sus redes.

## Parar y seguir

<p><picture>
  <source media="(max-width: 600px)" srcset="images/guide/stop-small.es.svg">
  <img src="images/guide/stop.es.svg" alt="Guardar y parar: deja de usar memoria. Al volver, todo sigue en marcha donde estaba. Apagar: como un ordenador: conserva los discos, no lo que estaba en marcha. Empezar de nuevo: vuelve al principio del ejercicio. Pierdes lo que hayas hecho en él." width="100%">
</picture></p>

Al cerrar la aplicación, los laboratorios se guardan solos. En **Ajustes** puedes dejarlos encendidos.

## Prácticas que cambian

Algunas certificaciones sortean sus prácticas. Cada una encadena varios ejercicios, y el siguiente continúa en las mismas máquinas. Si te saltas uno que otro necesita, la aplicación lo deja resuelto.

- **Otra práctica** crea un laboratorio nuevo, con otros ejercicios y otros datos.
- **Repetir la práctica** vuelve a crear la misma.

## Cuando no cabe todo

Puede haber varios laboratorios encendidos a la vez. Cada máquina recibe hasta lo ideal que declara su certificación, y nunca menos que el mínimo. Lo que pasa del mínimo deja siempre libre una cuarta parte de la memoria de tu equipo, para tus otros programas. Si otro laboratorio necesita memoria, las demás ceden la que no usan.

Si aun así no cabe, la aplicación dice cuánta falta y te deja elegir qué laboratorio guardar. En **Ajustes**, **Memoria siempre libre** reserva una parte para tu equipo.

## Redes e internet

Un laboratorio no ve a los demás, ni a tu equipo, ni a tu red. Por eso puedes tener dos con las mismas direcciones, salvo con Docker.

Si la certificación pide internet, sus máquinas salen sin ver nada más, salvo para pedirle a tu equipo su dirección y los nombres de internet. En Hyper-V lo hacen por la red `Default Switch`, y en KVM por la propia aplicación. No se crea ni cambia ninguna red NAT ni el cortafuegos.

## Casos especiales

**Solo tienes la consola.** Algunos ejercicios dejan una máquina que no arranca o a la que nadie puede entrar. Entonces la página te da la orden de su consola: lo que mostraría su pantalla desde que se enciende, con el menú de arranque. Si no aparece nada, pulsa Intro. Se sale con `Ctrl+]`. Hay consola en Hyper-V, KVM y Proxmox.

**Se entra por la consola.** Los equipos de red y los Linux que nadie prepara no tienen otra entrada. La página te da la misma orden y, si es un Linux, el usuario y la contraseña que trae. Antes de corregir, la aplicación cierra la sesión que tengas abierta en ella y entra con las contraseñas del ejercicio.

**Cambias tu contraseña en Windows.** Lo que se comprueba con tu usuario sigue funcionando, salvo lo que necesita esa contraseña: llegar a otras máquinas en tu nombre o abrir lo que Windows protege con ella. Si tu cuenta acaba bloqueada o deshabilitada, no se puede comprobar nada con tu usuario hasta que la dejes como estaba.

**Una máquina tiene otras dentro.** En KVM y Proxmox no se puede guardar lo que tenía en marcha. Al guardar el laboratorio o crear un punto, esa máquina se apaga, y después arranca de nuevo. Lo que hay en su disco sigue ahí.

**Se comprueba qué programas usas.** Solo en algunos ejercicios, y avisándote antes. Las máquinas apuntan cuándo usas los que pide el ejercicio, con todo lo que escribes detrás de su nombre. No cuenta lo que arrancan por su cuenta el sistema, sus tareas programadas o la sesión al abrirse. Ese registro no sale del laboratorio y se borra con él. Si el registro no está entero, por ejemplo porque has apagado la auditoría del sistema o has vaciado sus registros, lo que no se puede saber no cuenta como correcto, y el resultado dice por qué. Un equipo de red no apunta nada: el ejercicio lo dice antes de empezar, y ahí no cuenta lo que pide sobre los programas.

<br>

<p align="center">
<b>Siguiente</b><br><br>
<a href="exams.es.md"><img src="images/guide/card-exams.es.svg" alt="Hacer un simulacro. El reloj, el corte de internet y la entrega" width="468"></a>
</p>
